//! Position-independent features of every indexed function of one binary.
//!
//! One linear decode of each function's extent gives two 32-bit tokens per
//! instruction, the references behind every masked operand, the constants,
//! and the shape of the control-flow graph. Operands that only say where
//! the code or its data was placed are masked, so the same function built
//! at another address has the same tokens.
//!
//! The file is a [`nav_file`] container beside the function index it was
//! built from. A build that runs out of budget saves what it has between
//! batches and continues on the next call.

use std::{
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::Path,
    time::Instant,
};

use anyhow::{Context, Result, ensure};
use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, Mnemonic, OpKind, Register,
};
use serde::{Deserialize, Serialize};

use super::exceptions::{self, Exceptions};
use crate::{
    analysis::InstructionSet,
    function_index::{FunctionIndex, NameKind},
    image::Image,
    nav_file::{self, ReadOutcome, u32_at, u64_at},
    store::object_directory,
};

pub(crate) const FEATURES_PROFILE: &str = crate::with_fork_revision!("diff-features-v13");
const MAGIC: &[u8; 8] = b"ZWDFEA01";
const PARTIAL_MAGIC: &[u8; 8] = b"ZWDFPT01";
const FILE_NAME: &str = "diff-features-v1.zwi";
const PARTIAL_NAME: &str = "diff-features-v1.partial";
/// Bytes of the features file of one build, written and read back. The
/// tables grow with the code and data of the image (about twice the size of
/// the file); an image that needs more is refused with this limit and its
/// size, as soon as the tables decoded so far show it.
const MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
/// What an error calls the file.
const WHAT: &str = "the diff features of this image";
/// Bytes of one function decoded. A larger extent is cut there and flagged.
pub(crate) const MAX_FUNCTION_BYTES: u64 = 4 * 1024 * 1024;
/// Bytes decoded for a function whose end the index does not know.
const UNKNOWN_EXTENT_BYTES: u64 = 64 * 1024;
const MAX_INSTRUCTIONS: usize = 64_000_000;
const MAX_REFERENCES: usize = 16_000_000;
const MAX_CONSTANTS_PER_FUNCTION: usize = 64;
/// Invalid encodings after which a function's decode stops.
const MAX_INVALID: u32 = 64;
/// Bytes behind a function's code read as padding.
const MAX_PADDING: u64 = 4096;
const BATCH_FUNCTIONS: usize = 256;
/// Instructions after an `adrp` within which its page still pairs with a
/// low-12 offset. Every write the decoder models to the register ends the
/// pairing earlier.
const ADRP_WINDOW: u32 = 1024;
/// Longest string read behind a data reference.
pub(crate) const MAX_STRING_BYTES: usize = 256;
const MIN_STRING_CHARS: usize = 4;
const FUNC_BYTES: usize = 72;
const REF_BYTES: usize = 16;
const STRING_BYTES: usize = 16;
const PLACE_BYTES: usize = 48;
const PIECE_BYTES: usize = 24;
const VTABLE_BYTES: usize = 32;
/// Slots of one virtual table read.
const MAX_VTABLE_SLOTS: usize = 4096;
/// The most base classes an MSVC class hierarchy descriptor is read with.
const MAX_BASE_CLASSES: u32 = 4096;
/// Pieces of code outside every function decoded (see [`Piece`]).
const MAX_PIECES: usize = 1_000_000;
/// The view of an address inside an object of known extent that a pointer in
/// data names (a virtual table's functions, the middle of a table read by
/// signed index): the offset into the object, and a pointer to the whole of
/// it, as code may read either side of the address. A reference in code has
/// such a place only where a constructor or destructor stores the address
/// point of a virtual table in its object (see [`super::source_pointers`]);
/// any other address in an object may be computed from its neighbour's.
pub(crate) const INSIDE: u16 = u16::MAX;
/// The view of the start of such an object where the place there is not all
/// it holds, or is keyed by where it lies (see [`entire_target`]).
const ENTIRE: u16 = u16::MAX - 1;
/// The view a pointer of the source has of read-only data of no known extent
/// that lies in no object of one (a literal, a constant the compiler made):
/// the object lies between the bounds of objects the image shows before and
/// behind the address, so what the image holds between them covers all a
/// reader may read of it (see [`Place::open`]). One for data that points
/// there and for the code of [`super::source_pointers`].
pub(crate) const FOLLOWED: u16 = u16::MAX - 2;

/// How far the data that only data points to is read and compared. What lies
/// past a limit is unproven for every reader.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Limits {
    /// Bytes and places read (see [`FeaturesHeader::places_cut`]).
    pub pointed_bytes: u64,
    pub pointed_places: usize,
    /// Places that lead back to each other keyed as one graph: the pointers
    /// between those of a larger group are not in their keys, which say so
    /// (`matcher::CUT`).
    pub group: usize,
    /// Places followed to compare the data of two rivals for one pair (see
    /// `matcher::same_graph`): a call to rivals that read more is unproven.
    pub graph: usize,
    /// Pointers read for that over every two rivals of an image: what the
    /// data behind many of them has in common is read for each. Past it no
    /// more calls to rivals are proven. Also the pairs of places compared
    /// side by side where a limit cut the data behind them (see
    /// `matcher::Unsaid`).
    pub graphs: usize,
}

/// Lower limits, for tests: `bytes=N,places=N,group=N,graph=N,graphs=N`,
/// each optional.
const LOWER_LIMITS: &str = "ZWORD_DIFF_LIMITS";

impl Limits {
    pub fn get() -> Self {
        let mut limits = Self {
            pointed_bytes: 256 << 20,
            pointed_places: 2_000_000,
            group: 256,
            graph: 1 << 16,
            graphs: 1 << 21,
        };
        let lower = std::env::var(LOWER_LIMITS).unwrap_or_default();
        for (name, value) in lower.split(',').filter_map(|limit| limit.split_once('=')) {
            let Ok(value) = value.parse::<u64>() else {
                continue;
            };
            let count = usize::try_from(value).unwrap_or(usize::MAX);
            match name {
                "bytes" => limits.pointed_bytes = limits.pointed_bytes.min(value),
                "places" => limits.pointed_places = limits.pointed_places.min(count),
                "group" => limits.group = limits.group.min(count),
                "graphs" => limits.graphs = limits.graphs.min(count),
                "graph" => limits.graph = limits.graph.min(count),
                _ => {}
            }
        }
        limits
    }
}

/// Entries of a jump table read (eight bytes each fit one mapped read).
const MAX_TABLE_ENTRIES: usize = 512;
/// A jump table entry that lands at the start of another function (see
/// `place_rows`).
const OUTSIDE: u32 = u32::MAX;
/// How far a function with an indirect jump is analyzed for the switches
/// whose tables it reads.
const SWITCH_LIMITS: crate::analysis::Limits = crate::analysis::Limits {
    max_instructions: 100_000,
    max_blocks: 10_000,
};
/// Most chained unwind rows read after a function for its extent.
const MAX_CHAINED_PARTS: usize = 64;
/// Relative relocations read to find pointers in read-only data.
pub(crate) const MAX_RELATIVE_RELOCATIONS: usize = 16_000_000;
/// Token of an encoding the decoder rejects.
const INVALID_TOKEN: u32 = 0x1bad_c0de;

pub(crate) mod flag {
    /// The decoder rejected at least one encoding inside the extent.
    pub const INVALID: u32 = 1;
    /// The index gives no end; the decode stopped at the first return or
    /// jump that no earlier branch passes.
    pub const EXTENT_GUESSED: u32 = 2;
    /// The extent is larger than the per-function bound.
    pub const TRUNCATED: u32 = 4;
    /// The function has a jump through a register or a table.
    pub const INDIRECT_JUMP: u32 = 8;
    /// No byte of the extent could be read as code.
    pub const UNREADABLE: u32 = 16;
    /// The binary's instruction or reference bound was reached before
    /// this function.
    pub const SKIPPED: u32 = 32;
    /// The function holds a number that may be the address of a variable
    /// the loader copies into the image with a constant folded into it (see
    /// [`super::Layout::folded_immediate`]).
    pub const FAR_FROM_COPY: u32 = 64;
}

/// FNV-1a with a final mix: a fixed, portable hash. The standard library's
/// hasher is not specified to stay the same between releases.
#[derive(Clone, Copy)]
pub(crate) struct Hash(u64);

impl Hash {
    pub fn new(tag: u8) -> Self {
        let mut hash = Self(0xcbf2_9ce4_8422_2325);
        hash.byte(tag);
        hash
    }

    pub fn byte(&mut self, byte: u8) {
        self.0 = (self.0 ^ u64::from(byte)).wrapping_mul(0x0000_0100_0000_01b3);
    }

    pub fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.byte(*byte);
        }
    }

    pub fn u32(&mut self, value: u32) {
        self.bytes(&value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.bytes(&value.to_le_bytes());
    }

    pub fn finish(self) -> u64 {
        let mut value = self.0;
        value ^= value >> 33;
        value = value.wrapping_mul(0xff51_afd7_ed55_8ccd);
        value ^= value >> 33;
        value = value.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        value ^ (value >> 33)
    }

    pub fn finish32(self) -> u32 {
        let value = self.finish();
        (value ^ (value >> 32)) as u32
    }
}

/// The instruction sets the diff decodes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Isa {
    X86 { bits: u32 },
    Aarch64,
}

impl Isa {
    pub fn for_format(format: &str, architecture: &str) -> Option<Self> {
        match InstructionSet::for_format(format, architecture)? {
            InstructionSet::X86 => Some(Self::X86 { bits: 64 }),
            InstructionSet::X86_32 => Some(Self::X86 { bits: 32 }),
            InstructionSet::Aarch64 => Some(Self::Aarch64),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum RefKind {
    /// A direct call.
    Call = 0,
    /// A direct jump or branch that leaves the function's extent.
    Jump = 1,
    /// An address an instruction computes or reads from.
    Data = 2,
    /// A call through the pointer stored at the target.
    SlotCall = 3,
    /// A jump through the pointer stored at the target.
    SlotJump = 4,
}

impl RefKind {
    fn from_u32(value: u32) -> Option<Self> {
        Some(match value {
            0 => Self::Call,
            1 => Self::Jump,
            2 => Self::Data,
            3 => Self::SlotCall,
            4 => Self::SlotJump,
            _ => return None,
        })
    }

    pub fn is_transfer(self) -> bool {
        self != Self::Data
    }
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Reference {
    pub target: u64,
    /// Ordinal of the instruction among the function's tokens.
    pub instruction: u32,
    pub kind: RefKind,
    /// Bytes an instruction reads or writes at exactly the target (a
    /// scalar access through an address with no register); zero when the
    /// address is computed, indexed or taken.
    pub width: u8,
    /// Which view of the target the referring code has (see
    /// [`Place::view`]): zero for the one every reference shares.
    pub view: u16,
    /// The target is a displacement or an addend the code adds a register
    /// to, and nothing proves which object the sum lies in. A compiler
    /// folds the constant part of an index into it (`tab[i - 2]` reads at
    /// `tab - 8` plus the index), so it may be the address of the object
    /// before the one the code reads: what lies there never proves what
    /// the code reads. Not set where the function's own switch bounds the
    /// index (see [`place_rows`]).
    pub indexed: bool,
    /// A data reference that reads a GOT slot a `GLOB_DAT` or `JUMP_SLOT`
    /// relocation binds to a symbol the image defines (another module may
    /// interpose it): the target is the symbol's address in the image,
    /// which the slot holds only where nothing interposes it. Where the
    /// instruction does more than read the slot's value (it takes the
    /// slot's address, writes it, or reads past it), the target is the
    /// place it names, and nothing proves the reference.
    pub through: bool,
    /// An x86 conditional jump that leaves the function's extent.
    pub conditional: bool,
    /// An x86-64 unconditional jump that goes to no part of the function's
    /// own: a tail call. Behind the epilogue gcc jumps to none (see
    /// [`behind_epilogue`]), and the order of the unwind table may prove
    /// that the target is none (see [`leaves`]).
    pub tail: bool,
}

/// Views of one place: the most a stored reference row holds, in the bits
/// from [`VIEW_SHIFT`] up to the indexed mark.
const MAX_VIEW: u16 = 0x3fff;
/// The highest view of a switch's. Those above are [`INSIDE`] and
/// [`FOLLOWED`], less the bits a row has no room for.
const MAX_SWITCH_VIEW: u16 = MAX_VIEW - 0xf;
const VIEW_SHIFT: u32 = 17;
/// The bit of that word that says the reference is through a slot.
const THROUGH: u32 = 1 << 16;
/// The bits of that word's low byte that hold the kind, and the one that
/// says the reference is a conditional jump or a tail call.
const KIND_MASK: u32 = 0x3f;
const TAIL: u32 = 1 << 6;
const CONDITIONAL: u32 = 1 << 7;

impl Reference {
    /// The kind, tail call and conditional marks, width, slot mark, view and
    /// indexed mark in a stored row's last word.
    fn packed(&self) -> u32 {
        self.kind as u32
            | if self.conditional { CONDITIONAL } else { 0 }
            | if self.tail { TAIL } else { 0 }
            | u32::from(self.width) << 8
            | if self.through { THROUGH } else { 0 }
            | u32::from(self.view & MAX_VIEW) << VIEW_SHIFT
            | u32::from(self.indexed) << 31
    }

    /// A stored row; `None` for an unknown kind.
    fn from_row(row: &[u8]) -> Option<Self> {
        let packed = u32_at(row, 12);
        Some(Self {
            target: u64_at(row, 0),
            instruction: u32_at(row, 8),
            kind: RefKind::from_u32(packed & KIND_MASK)?,
            width: (packed >> 8) as u8,
            view: match (packed >> VIEW_SHIFT) as u16 & MAX_VIEW {
                view if view > MAX_SWITCH_VIEW => view | !MAX_VIEW,
                view => view,
            },
            indexed: packed >> 31 != 0,
            through: packed & THROUGH != 0,
            conditional: packed & CONDITIONAL != 0,
            tail: packed & TAIL != 0,
        })
    }

    /// How the reference reads its target: the bytes it accesses there and
    /// its view.
    pub fn access(&self) -> (u8, u16) {
        (self.width, self.view)
    }
}

/// How control leaves an instruction.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    Next,
    Call,
    /// A conditional branch, with its target when inside the function.
    Conditional(Option<u64>),
    /// An unconditional jump, with its target when inside the function.
    Jump(Option<u64>),
    IndirectJump,
    /// A return or a trap: nothing follows.
    Stop,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct DecodedInstruction {
    pub address: u64,
    pub strict: u32,
    pub loose: u32,
    pub flow: Flow,
    /// An x86 branch whose distance is one byte.
    pub short: bool,
    /// Its bytes.
    pub length: u8,
}

/// One function, decoded for comparison.
#[derive(Debug, Default)]
pub(crate) struct Decoded {
    pub instructions: Vec<DecodedInstruction>,
    pub references: Vec<Reference>,
    /// Distinct constants in order of first use.
    pub constants: Vec<u64>,
    pub flags: u32,
    /// Bytes of the extent that were decoded.
    pub bytes: u64,
    /// Tables the code indexes from the image base (an x64 PE image's
    /// `lea base, [__ImageBase]` then `[base + index * scale + table]`).
    pub based_tables: Vec<u64>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Block {
    /// Ordinals of the first instruction and of the one past the last.
    pub first: u32,
    pub end: u32,
    pub successors: [Option<u32>; 2],
    pub predecessors: u32,
    pub calls: u32,
}

impl Decoded {
    fn constant(&mut self, value: u64) {
        if (value as i64).unsigned_abs() >= 0x100
            && self.constants.len() < MAX_CONSTANTS_PER_FUNCTION
            && !self.constants.contains(&value)
        {
            self.constants.push(value);
        }
    }

    fn reference(&mut self, kind: RefKind, target: u64) {
        self.references.push(Reference {
            target,
            instruction: self.instructions.len() as u32,
            kind,
            width: 0,
            view: 0,
            indexed: false,
            through: false,
            conditional: false,
            tail: false,
        });
    }

    /// A call or jump through the slot at `target`, which reads the slot
    /// and nothing behind it.
    fn slot(&mut self, kind: RefKind, target: u64, instruction: &iced_x86::Instruction) {
        self.reference(kind, target);
        if let Some(reference) = self.references.last_mut() {
            reference.width = instruction.memory_size().size() as u8;
        }
    }

    /// A conditional jump that leaves the function's extent.
    fn conditional_jump(&mut self, target: u64) {
        self.reference(RefKind::Jump, target);
        if let Some(reference) = self.references.last_mut() {
            reference.conditional = true;
        }
    }

    /// A data reference whose target a register is added to (see
    /// [`Reference::indexed`]).
    fn indexed_reference(&mut self, target: u64) {
        self.references.push(Reference {
            target,
            instruction: self.instructions.len() as u32,
            kind: RefKind::Data,
            width: 0,
            view: 0,
            indexed: true,
            through: false,
            conditional: false,
            tail: false,
        });
    }

    /// A data reference to `address` read from a slot bound to the
    /// image's own symbol at `address`, or to the place `address` in such
    /// a slot (see [`Reference::through`]).
    fn reference_through(&mut self, address: u64, width: u8) {
        self.references.push(Reference {
            target: address,
            instruction: self.instructions.len() as u32,
            kind: RefKind::Data,
            width,
            view: 0,
            indexed: false,
            through: true,
            conditional: false,
            tail: false,
        });
    }

    /// A data reference that accesses `width` bytes at the target.
    fn access(&mut self, target: u64, width: u8) {
        self.references.push(Reference {
            target,
            instruction: self.instructions.len() as u32,
            kind: RefKind::Data,
            width,
            view: 0,
            indexed: false,
            through: false,
            conditional: false,
            tail: false,
        });
    }

    /// The ordinal of the first instruction at or above `address`.
    fn ordinal_at(&self, address: u64) -> Option<u32> {
        let at = self
            .instructions
            .partition_point(|instruction| instruction.address < address);
        (at < self.instructions.len()).then_some(at as u32)
    }

    /// Mix into each strict token of a branch inside the function how
    /// many instructions away its target is, so that two builds whose
    /// branches go to other blocks of the same instructions differ.
    fn mark_branch_targets(&mut self) {
        for ordinal in 0..self.instructions.len() {
            let (Flow::Conditional(Some(target)) | Flow::Jump(Some(target))) =
                self.instructions[ordinal].flow
            else {
                continue;
            };
            let distance = self
                .ordinal_at(target)
                .map_or(i64::MIN, |at| i64::from(at) - ordinal as i64);
            let instruction = &mut self.instructions[ordinal];
            if instruction.strict == INVALID_TOKEN {
                continue;
            }
            let mut hash = Hash::new(b'B');
            hash.u32(instruction.strict);
            hash.u64(distance as u64);
            instruction.strict = hash.finish32();
        }
    }

    /// Basic blocks in address order. A block starts at the entry, at a
    /// branch target inside the function, and after every branch.
    pub fn blocks(&self) -> Vec<Block> {
        let count = self.instructions.len();
        if count == 0 {
            return Vec::new();
        }
        let mut leader = vec![false; count];
        leader[0] = true;
        for (ordinal, instruction) in self.instructions.iter().enumerate() {
            let target = match instruction.flow {
                Flow::Conditional(target) | Flow::Jump(target) => target,
                _ => None,
            };
            if let Some(target) = target.and_then(|target| self.ordinal_at(target)) {
                leader[target as usize] = true;
            }
            if !matches!(instruction.flow, Flow::Next | Flow::Call) && ordinal + 1 < count {
                leader[ordinal + 1] = true;
            }
        }
        let mut block_of = vec![0_u32; count];
        let mut blocks: Vec<Block> = Vec::new();
        for ordinal in 0..count {
            if leader[ordinal] {
                blocks.push(Block {
                    first: ordinal as u32,
                    end: ordinal as u32,
                    successors: [None; 2],
                    predecessors: 0,
                    calls: 0,
                });
            }
            let block = blocks.last_mut().expect("the entry starts a block");
            block.end = ordinal as u32 + 1;
            if self.instructions[ordinal].flow == Flow::Call {
                block.calls += 1;
            }
            block_of[ordinal] = blocks.len() as u32 - 1;
        }
        for index in 0..blocks.len() {
            let last = blocks[index].end as usize - 1;
            let next = (last + 1 < count).then(|| block_of[last + 1]);
            let target = |target: Option<u64>| {
                target
                    .and_then(|target| self.ordinal_at(target))
                    .map(|ordinal| block_of[ordinal as usize])
            };
            let successors = match self.instructions[last].flow {
                Flow::Next | Flow::Call => [next, None],
                Flow::Conditional(to) => [next, target(to)],
                Flow::Jump(to) => [target(to), None],
                Flow::IndirectJump | Flow::Stop => [None, None],
            };
            blocks[index].successors = successors;
            for successor in successors.into_iter().flatten() {
                blocks[successor as usize].predecessors += 1;
            }
        }
        blocks
    }
}

/// Counts and the shape hash of a block list.
pub(crate) fn shape(blocks: &[Block]) -> (u32, u32, u32, u64) {
    let mut rows: Vec<(u32, u32, u32)> = blocks
        .iter()
        .map(|block| {
            (
                block.predecessors,
                block.successors.iter().flatten().count() as u32,
                block.calls,
            )
        })
        .collect();
    rows.sort_unstable();
    let mut hash = Hash::new(b'S');
    let (mut edges, mut calls) = (0_u32, 0_u32);
    for (predecessors, successors, block_calls) in rows {
        hash.u32(predecessors);
        hash.u32(successors);
        hash.u32(block_calls);
        edges += successors;
        calls += block_calls;
    }
    (blocks.len() as u32, edges, calls, hash.finish())
}

/// The hash of a strict token sequence.
pub(crate) fn sequence_hash(tokens: impl Iterator<Item = u32>) -> u64 {
    let mut hash = Hash::new(b'Q');
    for token in tokens {
        hash.u32(token);
    }
    hash.finish()
}

/// Where the image's memory is, to tell an address from a number.
pub(crate) struct Layout {
    mapped: Vec<(u64, u64)>,
    /// False when the image is mapped so low that small numbers would read
    /// as addresses. Immediates are then never taken as addresses.
    immediates_can_be_addresses: bool,
    /// The fields a PE image's base relocations patch, when it has them:
    /// an absolute address the code or data holds is always one of them,
    /// so a value in a field they leave alone is a number.
    relocated: Option<HashMap<u64, u8>>,
    /// An x64 PE image's preferred base (`__ImageBase`): code that loads
    /// it into a register reads tables at the base plus a displacement.
    image_base: Option<u64>,
    /// The variables of other modules the loader copies into the image, as
    /// (address, size).
    copies: Vec<(u64, u64)>,
}

/// Whether an address `offset` bytes from the start of an object of `size`
/// bytes is where a compiler moves the bound or the base of a loop over
/// the object to: the object, its end, and one step either way. A step is
/// an element at most, and no element is longer than the object.
pub(crate) fn near_object(offset: i64, size: u64) -> bool {
    let size = size.clamp(1, i64::MAX as u64 / 2) as i64;
    (-size..=2 * size).contains(&offset)
}

/// Below this a number is not taken for an address.
const LOWEST_ADDRESS: u64 = 0x10000;

/// What lies between two bounds: where its first byte that is not zero is,
/// and a hash of its bytes. `None` where that says nothing.
type Held = Option<(u64, u64)>;

impl Layout {
    pub fn new(image: &Image) -> Self {
        let mut mapped: Vec<(u64, u64)> = image
            .info
            .segments
            .iter()
            .filter(|segment| segment.memory_size != 0)
            .map(|segment| {
                (
                    segment.address,
                    segment.address.saturating_add(segment.memory_size),
                )
            })
            .collect();
        mapped.sort_unstable();
        let immediates_can_be_addresses = mapped
            .first()
            .is_some_and(|first| first.0 >= LOWEST_ADDRESS);
        Self {
            immediates_can_be_addresses,
            mapped,
            relocated: pe_relocated_fields(image),
            image_base: (image.info.format == "pe" && image.info.architecture == "x86_64")
                .then(|| image.pe64_layout().map(|layout| layout.image_base))
                .flatten(),
            copies: image
                .elf_copied_imports(MAX_RELATIVE_RELOCATIONS)
                .into_iter()
                .map(|(address, size, _, _)| (address, size))
                .collect(),
        }
    }

    pub fn is_mapped(&self, address: u64) -> bool {
        let at = self.mapped.partition_point(|range| range.1 <= address);
        self.mapped.get(at).is_some_and(|range| range.0 <= address)
            || self
                .mapped
                .iter()
                .any(|range| range.0 <= address && address < range.1)
    }

    fn immediate_address(&self, value: u64) -> bool {
        self.immediates_can_be_addresses && self.is_mapped(value)
    }

    /// Whether `value`, held in the field at `field` of the code or data,
    /// is an address: mapped, and patched by a base relocation where the
    /// image lists them.
    fn address_in_field(&self, value: u64, field: Option<u64>) -> bool {
        self.immediate_address(value)
            && match (&self.relocated, field) {
                (Some(relocated), Some(field)) => relocated.contains_key(&field),
                (Some(_), None) => false,
                (None, _) => true,
            }
    }

    /// Whether `value`, which no segment holds, is near a variable the
    /// loader copies into an image with a fixed base (see [`near_object`]):
    /// the end of a copy that ends the image, or a loop's bound past it.
    fn unmapped_near_copy(&self, value: u64) -> bool {
        self.immediates_can_be_addresses
            && !self.is_mapped(value)
            && self
                .copies
                .iter()
                .any(|(address, size)| near_object(value.wrapping_sub(*address) as i64, *size))
    }

    /// The segments, by address, of an image with a fixed base that copies
    /// variables of other modules; none for any other image.
    fn fixed_segments(&self) -> Vec<(u64, u64)> {
        if self.immediates_can_be_addresses && !self.copies.is_empty() {
            self.mapped.clone()
        } else {
            Vec::new()
        }
    }

    /// Whether `value`, which no segment holds, is the end of such a
    /// variable: the furthest a pointer that data holds goes past one.
    fn ends_image_and_copy(&self, value: u64) -> bool {
        self.immediates_can_be_addresses
            && !self.is_mapped(value)
            && self
                .copies
                .iter()
                .any(|(address, size)| value.checked_sub(*address) == Some(*size))
    }

    /// Whether the image has a fixed base and copies variables of other
    /// modules: its code then holds the address of a copy, with any
    /// constant folded into it, as a plain number.
    fn copies_at_fixed_addresses(&self) -> bool {
        self.immediates_can_be_addresses && !self.copies.is_empty()
    }

    /// Whether an immediate that names no place may be the address of a
    /// copy with a constant folded into it (`table[c - 2000000]`). The
    /// constant has no bound, so the sum may be any number, a small or a
    /// negative one too; what the field can hold and how the instruction
    /// uses it decide:
    ///
    /// - A relocation takes four bytes or eight, never one or two.
    /// - What is added to or compared with a 64-bit register, or fills all
    ///   64 bits of one, may be such an address at any value. What moves or
    ///   aligns RSP is the size of the frame.
    /// - 32 bits hold it zero-extended, within [`Self::folded_in_32_bits`].
    /// - Stored or moved whole, it has no register added to it, so it is
    ///   the address of a place in the object, or a step beside it. One
    ///   byte's numbers around zero, which programs store all the time, are
    ///   not taken for one.
    fn folded_immediate(&self, instruction: &Instruction, kind: OpKind, value: u64) -> bool {
        if !self.copies_at_fixed_addresses() {
            return false;
        }
        let register =
            (instruction.op0_kind() == OpKind::Register).then(|| instruction.op0_register());
        match kind {
            OpKind::Immediate64 => true,
            OpKind::Immediate32to64 => match instruction.mnemonic() {
                // Compilers move a number that is not negative to a
                // register in the 32-bit form.
                Mnemonic::Mov | Mnemonic::Push => {
                    let lowest = i64::from(i8::MIN);
                    let end = if register.is_some() { 0 } else { 1 << 7 };
                    !(lowest..end).contains(&(value as i64))
                }
                Mnemonic::Add | Mnemonic::Sub | Mnemonic::And => register != Some(Register::RSP),
                _ => true,
            },
            OpKind::Immediate32 => self.folded_in_32_bits(value),
            _ => false,
        }
    }

    /// Whether a 32-bit operand or result may be such an address: compilers
    /// fold no more into one than the 64 KiB below an object and the 16 MiB
    /// past it, for it to stay the low half of an address.
    fn folded_in_32_bits(&self, value: u64) -> bool {
        self.copies.iter().any(|(address, size)| {
            let lowest = address.saturating_sub(64 << 10).min(LOWEST_ADDRESS);
            let end = address.saturating_add(*size).saturating_add(16 << 20);
            (lowest..end.max(1 << 31)).contains(&value)
        })
    }

    /// Whether a memory operand's displacement that names no place may be
    /// such an address (see [`Self::folded_immediate`]): any four-byte one
    /// may, whatever its value, but one added to a segment's base, and a
    /// place in the function's own frame (see [`StackFrame`]). (Four bytes
    /// also hold a field far into a structure, and the zero of `lea rax,
    /// [rdi * 8]`: nothing tells them apart.) A `lea` of 32 bits is
    /// arithmetic on numbers.
    fn folded_displacement(&self, instruction: &Instruction) -> bool {
        self.copies_at_fixed_addresses()
            && instruction.memory_displ_size() >= 4
            && instruction.segment_prefix() == Register::None
            && (instruction.mnemonic() != Mnemonic::Lea
                || instruction.op0_register().size() == 8
                || self.folded_in_32_bits(instruction.memory_displacement64()))
    }

    /// Whether `value` lies between two segments of an image with no
    /// base relocations: a displacement there is an address a compiler
    /// moved off the start of a segment by the constant part of an index.
    fn between_segments(&self, value: u64) -> bool {
        self.immediates_can_be_addresses
            && self.relocated.is_none()
            && !self.is_mapped(value)
            && self.mapped.first().is_some_and(|first| first.0 <= value)
            && self.mapped.last().is_some_and(|last| value < last.0)
    }

    /// Whether a base relocation patches any of the bytes from `start` up
    /// to `end`; `None` when the image lists no base relocations.
    fn relocation_overlaps(&self, start: u64, end: u64) -> Option<bool> {
        let relocated = self.relocated.as_ref()?;
        Some((start.saturating_sub(7)..end).any(|field| {
            relocated
                .get(&field)
                .is_some_and(|width| field.saturating_add(u64::from(*width)) > start)
        }))
    }
}

/// Fields a PE32+ image's base relocations patch (`DIR64` and `HIGHLOW`
/// entries), by address, with the bytes each patches; `None` without a base relocation directory or
/// past the read bound, when nothing is known.
fn pe_relocated_fields(image: &Image) -> Option<HashMap<u64, u8>> {
    const MAX_RELOCATION_BYTES: u64 = 64 << 20;
    let layout = image.pe64_layout()?;
    let range = layout.base_relocations?;
    let size = range.end.checked_sub(range.start)?;
    if size == 0 || size > MAX_RELOCATION_BYTES {
        return None;
    }
    let bytes = mapped_bytes(image, range.start, range.end);
    if bytes.len() as u64 != size {
        return None;
    }
    let mut fields = HashMap::new();
    let mut at = 0;
    while at + 8 <= bytes.len() {
        let page = u32::from_le_bytes(bytes[at..at + 4].try_into().ok()?);
        let block = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().ok()?) as usize;
        if block < 8 || at + block > bytes.len() {
            break;
        }
        for entry in bytes[at + 8..at + block].chunks_exact(2) {
            let entry = u16::from_le_bytes([entry[0], entry[1]]);
            // IMAGE_REL_BASED_HIGHLOW patches 4 bytes, DIR64 8.
            let width = match entry >> 12 {
                3 => 4,
                10 => 8,
                _ => continue,
            };
            fields.insert(
                layout
                    .image_base
                    .wrapping_add(u64::from(page))
                    .wrapping_add(u64::from(entry & 0xfff)),
                width,
            );
        }
        at += block;
    }
    Some(fields)
}

/// The text of a string at `address`: NUL-terminated UTF-8 without control
/// characters, or UTF-16LE in the Latin-1 range, of 4 to 256 units.
pub(crate) fn string_at(image: &Image, address: u64) -> Option<String> {
    let bytes = image
        .read_mapped_prefix(address, 2 * MAX_STRING_BYTES + 2)
        .ok()?
        .bytes;
    let visible = |unit: u32| matches!(unit, 9 | 10 | 13) || (0x20..0x7f).contains(&unit);
    let end = bytes.iter().position(|byte| *byte == 0)?;
    if (MIN_STRING_CHARS..=MAX_STRING_BYTES).contains(&end)
        && let Ok(text) = std::str::from_utf8(&bytes[..end])
        && text
            .chars()
            .all(|character| visible(character as u32) || character as u32 >= 0xa0)
    {
        return Some(text.to_owned());
    }
    let mut text = String::new();
    for pair in bytes.chunks_exact(2) {
        let unit = u32::from(u16::from_le_bytes([pair[0], pair[1]]));
        if unit == 0 {
            return (text.chars().count() >= MIN_STRING_CHARS).then_some(text);
        }
        if !(visible(unit) || (0xa0..0x100).contains(&unit)) || text.len() >= MAX_STRING_BYTES {
            return None;
        }
        text.push(char::from_u32(unit)?);
    }
    None
}

/// Text of 1 to 3 printable ASCII characters and a NUL at `address`: a
/// string too short for [`string_at`] to tell from other bytes, taken as
/// one only where every reference takes its address (see
/// `short_strings`).
pub(crate) fn short_string_at(image: &Image, address: u64) -> Option<String> {
    let bytes = image
        .read_mapped_prefix(address, MIN_STRING_CHARS)
        .ok()?
        .bytes;
    let end = bytes.iter().position(|byte| *byte == 0)?;
    (end >= 1 && bytes[..end].iter().all(|byte| (0x20..0x7f).contains(byte)))
        .then(|| String::from_utf8_lossy(&bytes[..end]).into_owned())
}

/// Data targets that read as no string but hold 1 to 3 characters of
/// text and a NUL, where code only ever takes their address (`lea`) and
/// never reads a value of some width there: strings, as `string_at`'s
/// are. Read-only bytes alone (a place in writable data is keyed by where
/// it lies), never code, and never bytes that may hold an address (see
/// [`may_hold_address`]): an address whose low bytes happen to read as a
/// character and a NUL is a pointer, not text.
fn short_strings(
    image: &Image,
    layout: &Layout,
    references: &[&[u8]],
    targets: &mut HashMap<u64, Option<u64>>,
) {
    let read_only = ReadOnly::new(image);
    let relro = image.elf_relro_range();
    let mut taken: HashMap<u64, bool> = HashMap::new();
    for row in references
        .iter()
        .flat_map(|rows| (0..rows.len() / REF_BYTES).map(|at| &rows[at * REF_BYTES..][..REF_BYTES]))
    {
        if RefKind::from_u32(u32_at(row, 12) & KIND_MASK) != Some(RefKind::Data) {
            continue;
        }
        let only_taken = taken.entry(u64_at(row, 0)).or_insert(true);
        *only_taken &= (u32_at(row, 12) >> 8) as u8 == 0;
    }
    for (address, only_taken) in taken {
        if only_taken
            && targets.get(&address) == Some(&None)
            && read_only.end_of(address).is_some()
            && !image.is_executable_address(address)
            && let Some(text) = short_string_at(image, address)
            && !may_hold_address(
                image,
                layout,
                relro.as_ref(),
                address,
                text.len() as u64 + 1,
            )
        {
            targets.insert(address, Some(string_hash(&text).max(1)));
        }
    }
}

/// Whether the `length` bytes at `address` may be, or be part of, an
/// address the image holds: they lie where an ELF image keeps the
/// pointers its loader relocates (`PT_GNU_RELRO`), a base relocation
/// patches any of them (aligned or not), or, where the image lists no
/// base relocations, a 4- or 8-byte word they overlap holds a mapped
/// address, at any offset: a packed structure keeps a pointer at any.
fn may_hold_address(
    image: &Image,
    layout: &Layout,
    relro: Option<&std::ops::Range<u64>>,
    address: u64,
    length: u64,
) -> bool {
    let Some(end) = address.checked_add(length) else {
        return true;
    };
    if relro.is_some_and(|relro| relro.start < end && address < relro.end) {
        return true;
    }
    if let Some(overlaps) = layout.relocation_overlaps(address, end) {
        return overlaps;
    }
    // Every slot that overlaps the data, read at once where all are mapped.
    let (first, last) = (address.saturating_sub(7), end.saturating_add(7));
    let all = mapped_bytes(image, first, last);
    let all = (all.len() as u64 == last - first).then_some(all);
    [4u64, 8].into_iter().any(|width| {
        let mut slot = address.saturating_sub(width - 1);
        while slot < end {
            let read;
            let bytes = if let Some(all) = &all {
                let at = (slot - first) as usize;
                &all[at..all.len().min(at + width as usize)]
            } else {
                read = mapped_bytes(image, slot, slot.saturating_add(width));
                &read
            };
            if bytes.len() as u64 == width {
                let mut word = [0u8; 8];
                word[..width as usize].copy_from_slice(bytes);
                if layout.address_in_field(u64::from_le_bytes(word), Some(slot)) {
                    return true;
                }
            }
            slot = slot.saturating_add(1);
        }
        false
    })
}

pub(crate) fn string_hash(text: &str) -> u64 {
    let mut hash = Hash::new(b'T');
    hash.bytes(text.as_bytes());
    hash.finish()
}

/// Decodes functions of one image.
pub(crate) struct FunctionDecoder<'a> {
    pub image: &'a Image,
    pub isa: Isa,
    pub layout: Layout,
    /// Slots the loader fills (GOT entries of exported or hidden data,
    /// thread-local variables), with the address each stands for.
    slots: Slots,
    buffer: Vec<u8>,
}

/// Where thread-local variables are compared: at this address plus their
/// offset into the image's template, a range no image maps.
pub(crate) const TLS_SPACE: u64 = 0xfff0_0000_0000_0000;
/// Bytes of one thread-local variable's template compared.
const MAX_TLS_PLACE_BYTES: u64 = 1 << 20;
/// A thread-local access the code computes in a way not followed here
/// (the thread pointer itself, a local-dynamic module base kept for
/// later): never proven to correspond.
pub(crate) const TLS_UNKNOWN: u64 = TLS_SPACE - 0x1000;

/// Whether `target` stands for a thread-local variable (see [`TLS_SPACE`])
/// or for [`TLS_UNKNOWN`]. An address below zero, which a RIP-relative
/// operand reaches with a constant folded into it, lies above them all.
pub(crate) fn is_thread_local(target: u64) -> bool {
    (TLS_UNKNOWN..TLS_SPACE + (1 << 48)).contains(&target)
}

/// Where the functions that indirect functions' slots hold are named: at
/// this address plus the slot's, a range no image maps. The loader puts
/// there what the function's resolver returns, which no address of the
/// image says.
const INDIRECT_SPACE: u64 = 0xffe0_0000_0000_0000;

/// The target that names the function the loader puts in the `slot` of an
/// indirect function (see [`INDIRECT_SPACE`]).
pub(crate) fn indirect_target(slot: u64) -> u64 {
    INDIRECT_SPACE | slot
}

/// The slot whose function `target` names (see [`indirect_target`]).
pub(crate) fn indirect_slot(target: u64) -> Option<u64> {
    (target >> 48 == INDIRECT_SPACE >> 48).then_some(target & !INDIRECT_SPACE)
}

/// Where a pointer to the whole of an object lies (see [`ENTIRE`]).
const ENTIRE_SPACE: u64 = 0xffe1_0000_0000_0000;

/// The target that names the whole of the object that starts at `origin`,
/// in place of what a pointer to its start reads there (text up to its
/// terminator).
fn entire_target(origin: u64) -> u64 {
    ENTIRE_SPACE | origin
}

/// The start of the object `target` names the whole of.
pub(crate) fn entire_object(target: u64) -> Option<u64> {
    (target >> 48 == ENTIRE_SPACE >> 48).then_some(target & !ENTIRE_SPACE)
}

/// The slots of indirect functions (see `Image::elf_irelative_slots`), at
/// addresses [`indirect_target`] can name: every user address.
fn indirect_slots(image: &Image) -> Vec<(u64, u64)> {
    let mut slots = image.elf_irelative_slots(MAX_RELATIVE_RELOCATIONS);
    slots.retain(|(slot, _)| slot >> 48 == 0);
    slots
}

/// The slots the loader fills that the decoder resolves.
#[derive(Default)]
pub(crate) struct Slots {
    /// A pointer slot and the address it holds once loaded.
    bound: HashMap<u64, u64>,
    /// The slots of `bound` in the GOT, which the loader fills once: every
    /// instruction that reads one reads the address, where a pointer
    /// elsewhere may be written.
    got: HashMap<u64, u64>,
    /// The slots a relocation binds to a symbol the image defines by its
    /// name, with the symbol's address (see [`Reference::through`]).
    named: BTreeMap<u64, u64>,
    tls: Option<TlsSlots>,
}

/// Bytes of a slot the loader fills.
const SLOT_BYTES: u64 = 8;

/// What an instruction reads of a slot the loader binds.
enum SlotRead {
    /// The address the slot holds.
    Address(u64),
    /// The address of a symbol of the image's own that another module may
    /// interpose.
    Through(u64),
    /// Part of such a slot, in a way that is not followed.
    Unproven,
}

/// The thread-local storage of an image, as the decoder resolves it.
struct TlsSlots {
    /// GOT pairs of a module and an offset: the variable's address in
    /// [`TLS_SPACE`], and whether the pair names the module only.
    pairs: HashMap<u64, (u64, bool)>,
    /// Variables with a known size, as offset and size, by offset.
    extents: Vec<(u64, u64)>,
    memory_size: u64,
    /// The template's size rounded up to its alignment: a variable's
    /// offset from the thread pointer in an executable is its offset
    /// into the template less this.
    block: u64,
}

impl Slots {
    fn new(image: &Image) -> Self {
        let mut bound = image.elf_defined_symbol_slots(MAX_RELATIVE_RELOCATIONS);
        let tls = image.elf_tls(MAX_RELATIVE_RELOCATIONS).map(|tls| {
            for (slot, offset) in &tls.slots {
                bound.insert(*slot, TLS_SPACE + offset);
            }
            TlsSlots {
                pairs: tls
                    .pairs
                    .iter()
                    .map(|(slot, (offset, module))| (*slot, (TLS_SPACE + offset, *module)))
                    .collect(),
                extents: tls.extents,
                memory_size: tls.memory_size,
                block: tls.memory_size.next_multiple_of(tls.align),
            }
        });
        let mut named: BTreeMap<u64, u64> = image
            .elf_defined_slots(MAX_RELATIVE_RELOCATIONS)
            .into_iter()
            .map(|(slot, _, _, address, _)| (slot, address))
            .collect();
        let mut got = image.elf_got_slots(MAX_RELATIVE_RELOCATIONS);
        // An indirect function's slot holds what its resolver returns, not
        // the address its symbol gives, which is the resolver's.
        for (slot, _) in indirect_slots(image) {
            bound.remove(&slot);
            got.remove(&slot);
            if let Some(address) = named.get_mut(&slot) {
                *address = indirect_target(slot);
            }
        }
        Self {
            bound,
            got,
            named,
            tls,
        }
    }

    /// The reference of an instruction's `operand`, memory at the fixed
    /// address `target`, `width` bytes (zero where the instruction only
    /// takes the address), where a slot the loader binds decides it.
    fn read(
        &self,
        instruction: &Instruction,
        operand: u32,
        target: u64,
        width: usize,
    ) -> Option<SlotRead> {
        // The instruction reads the slot's value, or its low part, and
        // does nothing else with it.
        let reads = || {
            (1..=SLOT_BYTES as usize).contains(&width)
                && matches!(
                    iced_x86::InstructionInfoFactory::new()
                        .info(instruction)
                        .op_access(operand),
                    iced_x86::OpAccess::Read | iced_x86::OpAccess::CondRead
                )
        };
        let end = target.saturating_add(width.max(1) as u64);
        let first = target.saturating_sub(SLOT_BYTES - 1);
        if self.named.range(first..end).next().is_some() {
            return Some(match self.named.get(&target) {
                Some(&address) if address != 0 && reads() => SlotRead::Through(address),
                _ => SlotRead::Unproven,
            });
        }
        // A pointer loaded from a slot the loader binds: the code takes
        // that address, as `lea` of it would, and what lies there is
        // compared as for a direct reference.
        let load = width == SLOT_BYTES as usize
            && instruction.mnemonic() == Mnemonic::Mov
            && instruction.op0_kind() == OpKind::Register;
        if load && let Some(&address) = self.bound.get(&target) {
            return Some(SlotRead::Address(address));
        }
        self.got
            .get(&target)
            .filter(|_| reads())
            .map(|&address| SlotRead::Address(address))
    }

    /// The variable an access through the thread pointer at `offset`
    /// (`fs:[-8]`, local-exec) reaches.
    fn thread_pointer(&self, offset: i64) -> Option<u64> {
        let tls = self.tls.as_ref()?;
        let at = (tls.block as i64).checked_add(offset)?;
        (offset < 0 && at >= 0 && (at as u64) < tls.memory_size).then(|| TLS_SPACE + at as u64)
    }

    /// The variable whose extent holds `variable` (an address in
    /// [`TLS_SPACE`]): where an access with an index register starts.
    fn containing(&self, variable: u64) -> Option<u64> {
        let tls = self.tls.as_ref()?;
        let at = variable.checked_sub(TLS_SPACE)?;
        let index = tls.extents.partition_point(|&(start, _)| start <= at);
        let (start, size) = *tls.extents.get(index.checked_sub(1)?)?;
        (at - start < size).then_some(TLS_SPACE + start)
    }
}

impl<'a> FunctionDecoder<'a> {
    pub fn new(image: &'a Image, isa: Isa) -> Self {
        Self {
            image,
            isa,
            layout: Layout::new(image),
            slots: Slots::new(image),
            buffer: Vec::new(),
        }
    }

    /// Decode the function at `start`. `end` is exclusive; at or below
    /// `start` it is unknown.
    pub fn decode(&mut self, start: u64, end: u64) -> Decoded {
        let known = end > start;
        let length = if known {
            end - start
        } else {
            UNKNOWN_EXTENT_BYTES
        };
        self.decode_extent(start, length, known)
    }

    /// Code that starts no function, from `start` to where control stops,
    /// within `limit` (the next code that starts elsewhere): a branch to
    /// or past the limit leaves it.
    pub fn decode_piece(&mut self, start: u64, limit: u64) -> Decoded {
        let length = limit.saturating_sub(start).clamp(1, UNKNOWN_EXTENT_BYTES);
        self.decode_extent(start, length, false)
    }

    fn decode_extent(&mut self, start: u64, length: u64, known: bool) -> Decoded {
        let mut decoded = Decoded::default();
        let mut length = length;
        if !known {
            decoded.flags |= flag::EXTENT_GUESSED;
        }
        if length > MAX_FUNCTION_BYTES {
            length = MAX_FUNCTION_BYTES;
            decoded.flags |= flag::TRUNCATED;
        }
        let start = match self.isa {
            Isa::Aarch64 => start & !3,
            Isa::X86 { .. } => start,
        };
        self.buffer.clear();
        while (self.buffer.len() as u64) < length {
            let want = (length - self.buffer.len() as u64).min(64 * 1024) as usize;
            let Some(address) = start.checked_add(self.buffer.len() as u64) else {
                break;
            };
            match self.image.read_code(address, want) {
                Ok(bytes) if !bytes.is_empty() => {
                    let short = bytes.len() < want;
                    self.buffer.extend_from_slice(&bytes);
                    if short {
                        break;
                    }
                }
                _ => break,
            }
        }
        if self.buffer.is_empty() {
            decoded.flags |= flag::UNREADABLE;
            return decoded;
        }
        let bytes = std::mem::take(&mut self.buffer);
        match self.isa {
            Isa::X86 { bits } => {
                let image = self.image;
                let read_u32 = |address: u64| {
                    let bytes = image.read_code(address, 4).ok()?;
                    Some(u32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
                };
                decode_x86(
                    &self.layout,
                    &self.slots,
                    bits,
                    start,
                    &bytes,
                    known,
                    &read_u32,
                    &|from, target| leaves(image, from, target),
                    &mut decoded,
                )
            }
            Isa::Aarch64 => decode_aarch64(&self.layout, start, &bytes, known, &mut decoded),
        }
        self.buffer = bytes;
        decoded.mark_branch_targets();
        decoded
    }
}

/// Where a dynamic thread-local access stands (see [`decode_x86`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Dynamic {
    None,
    /// The instruction before took the address of a GOT pair: the
    /// variable's address, or the module's block's for a module-only pair.
    Pair(u64),
    /// The instruction before called with it: `rax` holds that address.
    Returned(u64),
}

/// The bit of a 64-bit general register (`rax` to `r15`), zero for any
/// other register.
fn register_bit(register: Register) -> u16 {
    let full = register.full_register();
    let at = (full as u32).wrapping_sub(Register::RAX as u32);
    if at < 16 && full.size() == 8 {
        1 << at
    } else {
        0
    }
}

/// Registers a Windows x64 call may change (`rax`, `rcx`, `rdx`, `r8` to
/// `r11`); the others keep their values across it.
const VOLATILE_REGISTERS: u16 = 0b0000_1111_0000_0111;

/// Most instructions read for [`image_base_registers`].
const MAX_BASE_FLOW_INSTRUCTIONS: usize = 1 << 16;

/// The registers that hold the image base at each instruction of an x64
/// PE function (a bit each, see [`register_bit`]), by address: those
/// `lea r, [__ImageBase]` loaded on every path that reaches it, where no
/// instruction on the way writes them and no call changes them. Paths
/// follow branches, and an indirect jump through a table indexed from the
/// base goes to the entries of that table. An instruction no path is known
/// to reach holds none. Empty when the function never loads the base.
fn image_base_registers(
    bits: u32,
    start: u64,
    bytes: &[u8],
    base: u64,
    read_u32: &dyn Fn(u64) -> Option<u32>,
) -> HashMap<u64, u16> {
    let mut decoder = Decoder::with_ip(bits, bytes, start, DecoderOptions::NONE);
    let mut instructions: Vec<Instruction> = Vec::new();
    let mut loads = false;
    while decoder.can_decode() && instructions.len() < MAX_BASE_FLOW_INSTRUCTIONS {
        let instruction = decoder.decode();
        loads |= instruction.mnemonic() == Mnemonic::Lea
            && instruction.is_ip_rel_memory_operand()
            && instruction.ip_rel_memory_address() == base;
        instructions.push(instruction);
    }
    if !loads {
        return HashMap::new();
    }
    let at = |address: u64| {
        instructions
            .binary_search_by_key(&address, Instruction::ip)
            .ok()
    };
    let mut info = iced_x86::InstructionInfoFactory::new();
    let mut entry: Vec<Option<u16>> = vec![None; instructions.len()];
    entry[0] = Some(0);
    let mut work = vec![0_usize];
    while let Some(ordinal) = work.pop() {
        let instruction = &instructions[ordinal];
        let Some(holds) = entry[ordinal] else {
            continue;
        };
        let mut out = holds;
        for used in info.info(instruction).used_registers() {
            if matches!(
                used.access(),
                iced_x86::OpAccess::Write
                    | iced_x86::OpAccess::CondWrite
                    | iced_x86::OpAccess::ReadWrite
                    | iced_x86::OpAccess::ReadCondWrite
            ) {
                out &= !register_bit(used.register());
            }
        }
        if instruction.mnemonic() == Mnemonic::Lea
            && instruction.is_ip_rel_memory_operand()
            && instruction.ip_rel_memory_address() == base
            && instruction.op0_kind() == OpKind::Register
        {
            out |= register_bit(instruction.op0_register());
        }
        let next = ordinal + 1;
        let target = || {
            (instruction.op0_kind() == OpKind::NearBranch64)
                .then(|| at(instruction.near_branch_target()))
                .flatten()
        };
        let mut successors: Vec<usize> = Vec::new();
        match instruction.flow_control() {
            FlowControl::Next | FlowControl::XbeginXabortXend => successors.push(next),
            FlowControl::Call | FlowControl::IndirectCall => {
                out &= !VOLATILE_REGISTERS;
                successors.push(next);
            }
            FlowControl::ConditionalBranch => {
                successors.push(next);
                successors.extend(target());
            }
            FlowControl::UnconditionalBranch => successors.extend(target()),
            FlowControl::IndirectBranch => {
                // The table the dispatch read, a few instructions back.
                let table = instructions[ordinal.saturating_sub(4)..ordinal]
                    .iter()
                    .rev()
                    .find(|load| {
                        load.op_count() == 2
                            && load.op1_kind() == OpKind::Memory
                            && load.memory_index_scale() == 4
                            && register_bit(load.memory_base()) & holds != 0
                    })
                    .map(|load| base.wrapping_add(load.memory_displacement64() & 0xffff_ffff));
                // Its entries, while each lands on an instruction here.
                if let Some(table) = table {
                    for ordinal in 0..MAX_TABLE_ENTRIES as u64 {
                        let landing = read_u32(table.wrapping_add(ordinal * 4))
                            .and_then(|entry| at(base.wrapping_add(u64::from(entry))));
                        match landing {
                            Some(landing) => successors.push(landing),
                            None => break,
                        }
                    }
                }
            }
            _ => {}
        }
        for successor in successors {
            if successor >= instructions.len() {
                continue;
            }
            let merged = entry[successor].map_or(out, |before| before & out);
            if entry[successor] != Some(merged) {
                entry[successor] = Some(merged);
                work.push(successor);
            }
        }
    }
    instructions
        .iter()
        .zip(entry)
        .filter_map(|(instruction, holds)| Some((instruction.ip(), holds.filter(|h| *h != 0)?)))
        .collect()
}

/// Whether the unwind table proves that a jump at `from` goes to no part of
/// the function it is in. In an image GNU ld linked, the FDE of a cold part
/// follows its function's (see [`crate::unwind_fragments::UnwindOrder`]).
/// Code whose FDE starts in a frame entered elsewhere is no function, so no
/// jump there is a tail call.
fn leaves(image: &Image, from: u64, target: u64) -> bool {
    let facts = image.unwind_facts();
    if facts.fragments.contains_key(&target) || facts.cold_parts.contains_key(&target) {
        return false;
    }
    image.elf_x64_unwind_order().is_some_and(|order| {
        order.apart(from, target, |first, second| {
            crate::elf_cold_parts::may_enter(image, first, second)
        })
    })
}

/// Whether the code behind `instruction` follows its function's epilogue
/// with no branch or call between, where `behind` says so of the code
/// before it. Only `leave` counts as the epilogue: gcc writes it nowhere
/// else, and only the function's return or a tail call is left behind an
/// epilogue.
///
/// So a jump out of the function here does not go to the part gcc moved out
/// of it (`f.cold`), though the code here may also be entered from
/// elsewhere, by a path that never had a frame. gcc chooses the parts
/// before it writes the epilogues. It does merge equal code afterwards,
/// such as two tail calls, but only code of the same part, so no jump to
/// the other part comes of that.
///
/// Nothing else that restores the stack or a register is a sign of the
/// epilogue: a `pop` of a register the ABI keeps may drop a stack argument
/// or load a value just pushed, and an `add rsp` may drop arguments.
fn behind_epilogue(behind: bool, instruction: &Instruction) -> bool {
    match instruction.mnemonic() {
        Mnemonic::Leave => true,
        Mnemonic::Push => false,
        _ => behind && instruction.flow_control() == FlowControl::Next,
    }
}

/// True when a function of unknown extent ends after this instruction:
/// control does not continue and no earlier branch goes further.
fn ends_unknown_extent(flow: Flow, next: u64, furthest: u64) -> bool {
    matches!(flow, Flow::Stop | Flow::Jump(_) | Flow::IndirectJump) && furthest < next
}

/// Whether `operand` is the instruction's first immediate, the one
/// [`iced_x86::ConstantOffsets::immediate_offset`] locates.
fn operand_is_first_immediate(instruction: &Instruction, operand: u32) -> bool {
    (0..operand).all(|before| {
        !matches!(
            instruction.op_kind(before),
            OpKind::Immediate8
                | OpKind::Immediate8_2nd
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64
        )
    })
}

/// What one body says of its stack frame: which displacements beside RSP,
/// or beside RBP as the frame pointer, are places in it (see
/// [`Layout::folded_displacement`]).
struct StackFrame {
    /// Some instruction sets RBP from RSP.
    rbp_set: bool,
    /// Some instruction writes anything else to RBP than that or the
    /// caller's value.
    rbp_other: bool,
    /// The most bytes the body can lower RSP by a constant, on all of its
    /// paths together.
    size: u64,
    /// Registers set to RSP less a constant: the end of a loop that touches
    /// each page of a large frame, once RSP is compared with one.
    ends: Vec<(Register, u64)>,
    /// The four-byte displacements beside RSP and beside RBP, with no index.
    beside: [Vec<i64>; 2],
    info: iced_x86::InstructionInfoFactory,
}

impl StackFrame {
    /// The return address, and room for arguments the caller passes on the
    /// stack: a function that takes more is not proven.
    const INCOMING: u64 = 8 + 256;
    const RED_ZONE: u64 = 128;

    fn new() -> Self {
        Self {
            rbp_set: false,
            rbp_other: false,
            size: 0,
            ends: Vec::new(),
            beside: [Vec::new(), Vec::new()],
            info: iced_x86::InstructionInfoFactory::new(),
        }
    }

    /// Whether every displacement seen is a place in the frame or in the
    /// arguments the caller passed. Every constant that moves RSP counts,
    /// though no path may meet them all: the size is an upper bound.
    fn holds_all(&self) -> bool {
        let [beside_rsp, beside_rbp] = &self.beside;
        let end = self.size.saturating_add(Self::INCOMING) as i64;
        let lowest = -(self.size.saturating_add(Self::RED_ZONE) as i64);
        beside_rsp.iter().all(|at| (0..end).contains(at))
            && (beside_rbp.is_empty() || self.rbp_set && !self.rbp_other)
            && beside_rbp.iter().all(|at| (lowest..end).contains(at))
    }

    /// Notes a four-byte displacement that names no place; whether it is
    /// for the whole body to say if it lies in the frame. With an index
    /// register nothing bounds the sum: the index may be a distance from
    /// the frame.
    fn takes(&mut self, instruction: &Instruction) -> bool {
        let beside = match instruction.memory_base() {
            Register::RSP => 0,
            Register::RBP => 1,
            _ => return false,
        };
        if instruction.memory_index() != Register::None {
            return false;
        }
        let at = instruction.memory_displacement64() as i64;
        // The pages are 4 KiB each.
        if at < 0 && at % 0x1000 == 0 && beside == 0 && instruction.mnemonic() == Mnemonic::Lea {
            self.ends
                .push((instruction.op0_register(), at.unsigned_abs()));
        }
        self.beside[beside].push(at);
        true
    }

    fn see(&mut self, instruction: &Instruction) {
        let writes_rsp = instruction.op0_kind() == OpKind::Register
            && instruction.op0_register() == Register::RSP;
        let constant = instruction.try_immediate(1).ok().map(|by| by as i64);
        let lowered = match (instruction.mnemonic(), constant) {
            (Mnemonic::Push, _) => 8,
            (Mnemonic::Sub, Some(by)) if writes_rsp => by.max(0) as u64,
            (Mnemonic::Add, Some(by)) if writes_rsp => by.min(0).unsigned_abs(),
            // Aligns the frame.
            (Mnemonic::And, Some(mask)) if writes_rsp && mask < 0 => !mask as u64,
            (Mnemonic::Cmp, None) if writes_rsp => {
                let end = instruction.op1_register();
                let found = self.ends.iter().position(|(register, _)| *register == end);
                found.map_or(0, |at| {
                    let (_, by) = self.ends.remove(at);
                    self.beside[0].retain(|seen| *seen != -(by as i64));
                    by
                })
            }
            _ => 0,
        };
        self.size = self.size.saturating_add(lowered).min(1 << 40);
        let from_stack = match instruction.mnemonic() {
            Mnemonic::Pop | Mnemonic::Leave => return,
            Mnemonic::Mov => {
                instruction.op1_kind() == OpKind::Register
                    && instruction.op1_register() == Register::RSP
            }
            Mnemonic::Lea => {
                instruction.memory_base() == Register::RSP
                    && instruction.memory_index() == Register::None
            }
            _ => false,
        };
        if from_stack
            && instruction.op0_kind() == OpKind::Register
            && instruction.op0_register() == Register::RBP
        {
            self.rbp_set = true;
        } else {
            self.rbp_other |= self
                .info
                .info(instruction)
                .used_registers()
                .iter()
                .any(|used| {
                    used.register().full_register() == Register::RBP
                        && !matches!(
                            used.access(),
                            iced_x86::OpAccess::None
                                | iced_x86::OpAccess::Read
                                | iced_x86::OpAccess::CondRead
                                | iced_x86::OpAccess::NoMemAccess
                        )
                });
        }
    }
}

fn x86_absolute_memory(instruction: &Instruction) -> bool {
    instruction.memory_base() == Register::None
        && instruction.memory_index() == Register::None
        && !matches!(instruction.segment_prefix(), Register::FS | Register::GS)
}

#[allow(clippy::too_many_arguments)]
fn decode_x86(
    layout: &Layout,
    slots: &Slots,
    bits: u32,
    start: u64,
    bytes: &[u8],
    known: bool,
    read_u32: &dyn Fn(u64) -> Option<u32>,
    apart: &dyn Fn(u64, u64) -> bool,
    decoded: &mut Decoded,
) {
    let end = start + bytes.len() as u64;
    let inside = |target: u64| target >= start && target < end;
    let mut decoder = Decoder::with_ip(bits, bytes, start, DecoderOptions::NONE);
    let mut instruction = Instruction::default();
    let mut after_stop = false;
    let mut invalid = 0_u32;
    let mut furthest = start;
    // A local-dynamic sequence: `lea rdi, [module pair]`, the call that
    // returns the module's block, then an access at an offset into it.
    let mut dynamic = Dynamic::None;
    let mut epilogue = false;
    // The registers that hold the image base at each instruction, on
    // every path that reaches it (see `image_base_registers`).
    let based = layout
        .image_base
        .map(|base| image_base_registers(bits, start, bytes, base, read_u32))
        .unwrap_or_default();
    // The first table indexed from the image base inside the extent: code
    // ends before it when nothing branches past it.
    let mut inline_table = u64::MAX;
    let mut frame = layout.copies_at_fixed_addresses().then(StackFrame::new);
    while decoder.can_decode() {
        if decoder.ip() >= inline_table && after_stop && furthest < inline_table {
            break;
        }
        decoder.decode_out(&mut instruction);
        let after_call = std::mem::replace(&mut dynamic, Dynamic::None);
        decoded.bytes = decoder.ip() - start;
        let holds_base = based.get(&instruction.ip()).copied().unwrap_or(0);
        if instruction.is_invalid() {
            decoded.flags |= flag::INVALID;
            invalid += 1;
            if invalid > MAX_INVALID {
                break;
            }
            decoded.instructions.push(DecodedInstruction {
                address: instruction.ip(),
                strict: INVALID_TOKEN,
                loose: INVALID_TOKEN,
                flow: Flow::Stop,
                short: false,
                length: instruction.len() as u8,
            });
            after_stop = true;
            continue;
        }
        // Alignment padding says where the linker put the next block, not
        // what the function does.
        if instruction.mnemonic() == Mnemonic::Nop
            || (after_stop && instruction.code() == Code::Int3)
        {
            continue;
        }
        if let Some(frame) = &mut frame {
            frame.see(&instruction);
        }
        let tail = bits == 64 && epilogue;
        epilogue = behind_epilogue(epilogue, &instruction);
        let mut strict = Hash::new(b'x');
        let mut loose = Hash::new(b'l');
        // A branch by its operation, whichever distance the assembler gave
        // it: how far the target lies is the linker's placement.
        strict.u32(instruction.code().as_near_branch() as u32);
        loose.u32(instruction.mnemonic() as u32);
        strict.byte(
            u8::from(instruction.has_rep_prefix())
                | u8::from(instruction.has_repne_prefix()) << 1
                | u8::from(instruction.has_lock_prefix()) << 2,
        );
        // Every legacy prefix, whether or not the decoded form shows it
        // (`notrack` and `bnd` on a branch, `xacquire`, a segment or an
        // address size): the bytes of an instruction beyond its form and
        // operands are then only its encoding (a redundant REX, a longer
        // displacement), never what it does.
        let at = (instruction.ip() - start) as usize;
        let mut prefixes = [0_u8; 15];
        let mut count = 0;
        for byte in bytes.iter().skip(at).take(instruction.len().min(15)) {
            if !matches!(
                byte,
                0xf0 | 0xf2 | 0xf3 | 0x2e | 0x36 | 0x3e | 0x26 | 0x64 | 0x65 | 0x66 | 0x67
            ) {
                break;
            }
            prefixes[count] = *byte;
            count += 1;
        }
        let prefixes = &mut prefixes[..count];
        prefixes.sort_unstable();
        for byte in prefixes.iter() {
            strict.byte(*byte);
        }
        // What an instruction does beyond its form and operands: the
        // EVEX opmask, zeroing or merging, embedded rounding, suppressed
        // exceptions and broadcast, and the size and element type of the
        // memory it reads (a broadcast element, not the full vector).
        strict.u32(instruction.op_mask() as u32);
        strict.byte(
            u8::from(instruction.zeroing_masking())
                | u8::from(instruction.suppress_all_exceptions()) << 1
                | u8::from(instruction.is_broadcast()) << 2,
        );
        strict.u32(instruction.rounding_control() as u32);
        strict.u32(instruction.memory_size() as u32);
        let flow_control = instruction.flow_control();
        let is_transfer = !matches!(flow_control, FlowControl::Next);
        let mut slot = None;
        for operand in 0..instruction.op_count() {
            match instruction.op_kind(operand) {
                OpKind::Register => {
                    strict.byte(1);
                    strict.u32(instruction.op_register(operand) as u32);
                    loose.byte(1);
                }
                OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64 => {
                    strict.byte(2);
                    loose.byte(2);
                }
                OpKind::FarBranch16 | OpKind::FarBranch32 => {
                    // A far branch's selector and offset are its target.
                    strict.byte(3);
                    strict.u32(u32::from(instruction.far_branch_selector()));
                    strict.u32(instruction.far_branch32());
                    loose.byte(3);
                }
                kind @ (OpKind::Immediate8
                | OpKind::Immediate8_2nd
                | OpKind::Immediate16
                | OpKind::Immediate32
                | OpKind::Immediate64
                | OpKind::Immediate8to16
                | OpKind::Immediate8to32
                | OpKind::Immediate8to64
                | OpKind::Immediate32to64) => {
                    let value = instruction.immediate(operand);
                    let wide = matches!(
                        kind,
                        OpKind::Immediate32 | OpKind::Immediate64 | OpKind::Immediate32to64
                    );
                    loose.byte(4);
                    let offsets = decoder.get_constant_offsets(&instruction);
                    let field = (offsets.has_immediate()
                        && operand_is_first_immediate(&instruction, operand))
                    .then(|| instruction.ip() + offsets.immediate_offset() as u64);
                    if wide && layout.address_in_field(value, field) {
                        strict.byte(4);
                        // An address the code adds to a register, as a
                        // memory operand's displacement.
                        // (Subtracted, it leaves a distance, through which
                        // nothing is read.)
                        if instruction.mnemonic() == Mnemonic::Add {
                            decoded.indexed_reference(value);
                        } else {
                            decoded.reference(RefKind::Data, value);
                        }
                    } else if wide && layout.unmapped_near_copy(value) {
                        strict.byte(4);
                        decoded.reference(RefKind::Data, value);
                    } else {
                        if layout.folded_immediate(&instruction, kind, value) {
                            decoded.flags |= flag::FAR_FROM_COPY;
                        }
                        strict.byte(5);
                        strict.u64(value);
                        decoded.constant(value);
                    }
                }
                OpKind::Memory => {
                    loose.byte(6);
                    strict.byte(6);
                    strict.u32(instruction.memory_base() as u32);
                    strict.u32(instruction.memory_index() as u32);
                    strict.u32(instruction.memory_index_scale());
                    strict.u32(instruction.segment_prefix() as u32);
                    let displacement = instruction.memory_displacement64();
                    let offsets = decoder.get_constant_offsets(&instruction);
                    let field = offsets
                        .has_displacement()
                        .then(|| instruction.ip() + offsets.displacement_offset() as u64);
                    let target = if instruction.is_ip_rel_memory_operand() {
                        Some(instruction.ip_rel_memory_address())
                    } else if x86_absolute_memory(&instruction) {
                        (layout.is_mapped(displacement)
                            && layout.relocated.as_ref().is_none_or(|relocated| {
                                field.is_some_and(|field| relocated.contains_key(&field))
                            }))
                        .then_some(displacement)
                    } else {
                        (instruction.memory_displ_size() >= 4
                            && (layout.address_in_field(displacement, field)
                                || layout.between_segments(displacement)
                                || layout.unmapped_near_copy(displacement)))
                        .then_some(displacement)
                    };
                    // A table the code indexes from the image base: the
                    // table, as data any other code indexes, not its
                    // displacement.
                    // The base is a register that holds the image base
                    // with any index, or the index, unscaled, with a base.
                    let (base, index) = (instruction.memory_base(), instruction.memory_index());
                    let based_operand = (register_bit(base) & holds_base != 0
                        && index != Register::None)
                        || (register_bit(index) & holds_base != 0
                            && instruction.memory_index_scale() == 1
                            && base != Register::None);
                    let table = (target.is_none()
                        && based_operand
                        && instruction.memory_displ_size() >= 4
                        && instruction.mnemonic() != Mnemonic::Lea)
                        .then_some(layout.image_base)
                        .flatten()
                        .and_then(|base| base.checked_add(displacement & 0xffff_ffff))
                        .filter(|table| layout.is_mapped(*table));
                    if let Some(table) = table {
                        strict.byte(8);
                        decoded.indexed_reference(table);
                        decoded.based_tables.push(table);
                        if inside(table) && table > instruction.ip() {
                            inline_table = inline_table.min(table);
                        }
                        continue;
                    }
                    match target {
                        Some(target) => {
                            strict.byte(1);
                            let direct = instruction.is_ip_rel_memory_operand()
                                || x86_absolute_memory(&instruction);
                            let pair = slots
                                .tls
                                .as_ref()
                                .and_then(|tls| tls.pairs.get(&target))
                                .filter(|_| direct && instruction.mnemonic() == Mnemonic::Lea);
                            if let Some(&(variable, module)) = pair {
                                // The pair the call takes: the variable it
                                // returns. A module-only pair returns the
                                // block, whose offsets follow in the code.
                                if module {
                                    decoded.reference(RefKind::Data, TLS_UNKNOWN);
                                } else {
                                    decoded.reference(RefKind::Data, variable);
                                }
                                dynamic = Dynamic::Pair(variable);
                            } else if is_transfer && direct {
                                slot = Some(target);
                            } else if direct && instruction.memory_index() == Register::None {
                                let taken = instruction.mnemonic() == Mnemonic::Lea;
                                let width = if taken {
                                    0
                                } else {
                                    instruction.memory_size().size()
                                };
                                let bytes = u8::try_from(width).unwrap_or(0);
                                match slots.read(&instruction, operand, target, width) {
                                    Some(SlotRead::Address(address)) => {
                                        decoded.reference(RefKind::Data, address);
                                    }
                                    Some(SlotRead::Through(address)) => {
                                        decoded.reference_through(address, 0);
                                    }
                                    Some(SlotRead::Unproven) => {
                                        decoded.reference_through(target, bytes);
                                    }
                                    None if taken => decoded.reference(RefKind::Data, target),
                                    None => decoded.access(target, bytes),
                                }
                            } else if direct
                                || !(layout.is_mapped(target) || layout.between_segments(target))
                            {
                                decoded.reference(RefKind::Data, target);
                            } else {
                                decoded.indexed_reference(target);
                            }
                        }
                        None => {
                            if layout.folded_displacement(&instruction)
                                && !frame
                                    .as_mut()
                                    .is_some_and(|frame| frame.takes(&instruction))
                            {
                                decoded.flags |= flag::FAR_FROM_COPY;
                            }
                            strict.byte(0);
                            strict.u64(displacement);
                            let width = u8::try_from(instruction.memory_size().size()).unwrap_or(0);
                            let plain = instruction.memory_index() == Register::None;
                            if instruction.segment_prefix() == Register::FS
                                && instruction.memory_base() == Register::None
                                && !plain
                                && slots.tls.is_some()
                            {
                                // An element through the thread pointer
                                // and an index: the whole variable that
                                // holds the offset, or, with no sizes to
                                // say which, the template from there on,
                                // as for a table and an index.
                                match slots.thread_pointer(displacement as i64) {
                                    Some(at) => decoded
                                        .indexed_reference(slots.containing(at).unwrap_or(at)),
                                    None => decoded.reference(RefKind::Data, TLS_UNKNOWN),
                                }
                            } else if instruction.segment_prefix() == Register::FS
                                && instruction.memory_base() == Register::None
                                && plain
                                && slots.tls.is_some()
                            {
                                // Through the thread pointer (local-exec):
                                // the variable at that offset; the pointer
                                // itself, taken to compute an address, is
                                // not followed.
                                match slots.thread_pointer(displacement as i64) {
                                    Some(variable) => decoded.access(variable, width),
                                    None if displacement == 0 => {
                                        decoded.reference(RefKind::Data, TLS_UNKNOWN)
                                    }
                                    None => {}
                                }
                            } else if let Dynamic::Returned(base) = after_call
                                && plain
                                && matches!(instruction.memory_base(), Register::RAX)
                                && let Some(tls) = &slots.tls
                                && let Some(variable) = base.checked_add(displacement)
                                && variable < TLS_SPACE + tls.memory_size
                            {
                                decoded.access(variable, width);
                            }
                        }
                    }
                }
                other => {
                    strict.byte(7);
                    strict.u32(other as u32);
                    loose.byte(7);
                }
            }
        }
        let near = matches!(
            instruction.op0_kind(),
            OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
        )
        .then(|| instruction.near_branch_target());
        if let Dynamic::Pair(base) = after_call
            && flow_control == FlowControl::Call
        {
            dynamic = Dynamic::Returned(base);
        }
        let flow = match flow_control {
            FlowControl::Next | FlowControl::XbeginXabortXend => Flow::Next,
            FlowControl::Call => {
                if let Some(target) = near {
                    decoded.reference(RefKind::Call, target);
                }
                Flow::Call
            }
            FlowControl::IndirectCall => {
                if let Some(slot) = slot {
                    decoded.slot(RefKind::SlotCall, slot, &instruction);
                }
                Flow::Call
            }
            FlowControl::ConditionalBranch => match near {
                Some(target) if inside(target) => Flow::Conditional(Some(target)),
                Some(target) => {
                    decoded.conditional_jump(target);
                    Flow::Conditional(None)
                }
                None => Flow::Conditional(None),
            },
            FlowControl::UnconditionalBranch => match near {
                Some(target) if inside(target) => Flow::Jump(Some(target)),
                Some(target) => {
                    decoded.reference(RefKind::Jump, target);
                    if let Some(reference) = decoded.references.last_mut() {
                        reference.tail = tail || bits == 64 && apart(instruction.ip(), target);
                    }
                    Flow::Jump(None)
                }
                None => Flow::Jump(None),
            },
            FlowControl::IndirectBranch => match slot {
                Some(slot) => {
                    decoded.slot(RefKind::SlotJump, slot, &instruction);
                    Flow::Jump(None)
                }
                None => {
                    decoded.flags |= flag::INDIRECT_JUMP;
                    Flow::IndirectJump
                }
            },
            FlowControl::Return | FlowControl::Interrupt | FlowControl::Exception => {
                // `int n` other than a breakpoint returns to the next
                // instruction; a fast-fail (`int 0x29`) does not, and the
                // two builds agree on it either way.
                if instruction.code() == Code::Int_imm8 && instruction.immediate8() != 0x29 {
                    Flow::Next
                } else {
                    Flow::Stop
                }
            }
        };
        if let Flow::Conditional(Some(target)) | Flow::Jump(Some(target)) = flow {
            furthest = furthest.max(target);
        }
        after_stop = matches!(flow, Flow::Stop | Flow::Jump(_) | Flow::IndirectJump);
        decoded.instructions.push(DecodedInstruction {
            address: instruction.ip(),
            strict: strict.finish32(),
            loose: loose.finish32(),
            flow,
            short: instruction.code() != instruction.code().as_near_branch(),
            length: instruction.len() as u8,
        });
        if !known && ends_unknown_extent(flow, decoder.ip(), furthest) {
            break;
        }
    }
    if frame.is_some_and(|frame| !frame.holds_all()) {
        decoded.flags |= flag::FAR_FROM_COPY;
    }
}

fn sign_extend(value: u32, bits: u32) -> i64 {
    let shift = 64 - bits;
    ((u64::from(value) << shift) as i64) >> shift
}

fn decode_aarch64(_layout: &Layout, start: u64, bytes: &[u8], known: bool, decoded: &mut Decoded) {
    let end = start + bytes.len() as u64;
    let inside = |target: u64| target >= start && target < end;
    // The page an `adrp` put in a register, and the instruction count then.
    let mut pages: [Option<(u64, u32)>; 32] = [None; 32];
    // A constant being assembled by `movz` and `movk`.
    let mut moving: Option<(u32, u64)> = None;
    let mut count = 0_u32;
    let mut after_stop = false;
    let mut invalid = 0_u32;
    let mut furthest = start;
    for (index, chunk) in bytes.chunks_exact(4).enumerate() {
        let pc = start + 4 * index as u64;
        let word = u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
        decoded.bytes = pc + 4 - start;
        count += 1;
        // `nop`, and zero or `udf` words after the end of a path: padding.
        if word == 0xd503_201f || (after_stop && word >> 16 == 0) {
            continue;
        }
        let rd = (word & 31) as usize;
        let rn = ((word >> 5) & 31) as usize;
        let is_move_wide = word & 0x1f80_0000 == 0x1280_0000;
        if let Some((register, value)) = moving
            && !(is_move_wide && (word >> 29) & 3 == 3 && rd as u32 == register)
        {
            decoded.constant(value);
            moving = None;
        }
        let live = |pages: &[Option<(u64, u32)>; 32], register: usize| {
            pages[register]
                .filter(|(_, at)| register != 31 && count - at <= ADRP_WINDOW)
                .map(|(page, _)| page)
        };
        let mut masked = word;
        let mut loose = word >> 21;
        let mut flow = Flow::Next;
        let branch = |decoded: &mut Decoded, target: u64, conditional: bool| {
            if inside(target) {
                if conditional {
                    Flow::Conditional(Some(target))
                } else {
                    Flow::Jump(Some(target))
                }
            } else {
                decoded.reference(RefKind::Jump, target);
                if conditional {
                    Flow::Conditional(None)
                } else {
                    Flow::Jump(None)
                }
            }
        };
        if word >> 16 == 0 {
            // `udf`: permanently undefined.
            decoded.flags |= flag::INVALID;
            invalid += 1;
            if invalid > MAX_INVALID {
                break;
            }
            flow = Flow::Stop;
        } else if word & 0x7c00_0000 == 0x1400_0000 {
            // b and bl.
            let target = pc.wrapping_add_signed(sign_extend(word & 0x03ff_ffff, 26) << 2);
            masked = word & 0xfc00_0000;
            loose = masked >> 21;
            if word >> 31 == 1 {
                decoded.reference(RefKind::Call, target);
                flow = Flow::Call;
                for page in pages.iter_mut().take(19) {
                    *page = None;
                }
            } else {
                flow = branch(decoded, target, false);
            }
        } else if word & 0xff00_0010 == 0x5400_0000 || word & 0x7e00_0000 == 0x3400_0000 {
            // b.cond, cbz, cbnz.
            let target = pc.wrapping_add_signed(sign_extend((word >> 5) & 0x7_ffff, 19) << 2);
            masked = word & 0xff00_001f;
            loose = masked >> 21;
            flow = branch(decoded, target, true);
        } else if word & 0x7e00_0000 == 0x3600_0000 {
            // tbz, tbnz.
            let target = pc.wrapping_add_signed(sign_extend((word >> 5) & 0x3fff, 14) << 2);
            masked = word & 0xfff8_001f;
            loose = masked >> 21;
            flow = branch(decoded, target, true);
        } else if word & 0xfe00_0000 == 0xd600_0000 {
            // br, blr, ret and their authenticated forms; eret, drps.
            match (word >> 21) & 0xf {
                0 | 8 => {
                    decoded.flags |= flag::INDIRECT_JUMP;
                    flow = Flow::IndirectJump;
                }
                1 | 9 => {
                    flow = Flow::Call;
                    for page in pages.iter_mut().take(19) {
                        *page = None;
                    }
                }
                _ => flow = Flow::Stop,
            }
        } else if word & 0xffe0_001f == 0xd420_0000 {
            // brk.
            flow = Flow::Stop;
        } else if word & 0x1f00_0000 == 0x1000_0000 {
            // adr and adrp.
            let immediate = sign_extend(((word >> 5) & 0x7_ffff) << 2 | ((word >> 29) & 3), 21);
            masked = word & 0x9f00_001f;
            loose = masked >> 21;
            if word >> 31 == 1 {
                pages[rd] = Some(((pc & !0xfff).wrapping_add_signed(immediate << 12), count));
            } else {
                pages[rd] = None;
                decoded.reference(RefKind::Data, pc.wrapping_add_signed(immediate));
            }
        } else if word & 0x3b00_0000 == 0x1800_0000 {
            // A literal load.
            let target = pc.wrapping_add_signed(sign_extend((word >> 5) & 0x7_ffff, 19) << 2);
            masked = word & 0xff00_001f;
            loose = masked >> 21;
            decoded.reference(RefKind::Data, target);
            if word & 0x0400_0000 == 0 {
                pages[rd] = None;
            }
        } else if word & 0xff80_0000 == 0x9100_0000 {
            // 64-bit add with an unshifted immediate.
            let immediate = u64::from((word >> 10) & 0xfff);
            match live(&pages, rn) {
                Some(page) => {
                    masked = word & 0xffc0_03ff;
                    loose = masked >> 21;
                    decoded.reference(RefKind::Data, page.wrapping_add(immediate));
                }
                None => decoded.constant(immediate),
            }
            pages[rd] = None;
        } else if word & 0x3b00_0000 == 0x3900_0000 {
            // A load or store with a scaled unsigned offset.
            let vector = word & 0x0400_0000 != 0;
            let scale = if vector && (word >> 23) & 1 == 1 {
                4
            } else {
                word >> 30
            };
            let is_load = (word >> 22) & 1 == 1;
            if let Some(page) = live(&pages, rn) {
                let offset = u64::from((word >> 10) & 0xfff) << scale;
                masked = word & 0xffc0_03ff;
                loose = masked >> 21;
                decoded.reference(RefKind::Data, page.wrapping_add(offset));
            }
            if is_load && !vector {
                pages[rd] = None;
            }
        } else if is_move_wide {
            // movn, movz, movk.
            let shift = ((word >> 21) & 3) * 16;
            let piece = u64::from((word >> 5) & 0xffff) << shift;
            match (word >> 29) & 3 {
                2 => moving = Some((rd as u32, piece)),
                3 => {
                    if let Some((_, value)) = &mut moving {
                        *value = (*value & !(0xffff_u64 << shift)) | piece;
                    }
                }
                _ => {}
            }
            pages[rd] = None;
        } else if word & 0x1f00_0000 == 0x1100_0000 {
            // Other add and sub immediates (32-bit, shifted, flag-setting).
            let shift = if (word >> 22) & 1 == 1 { 12 } else { 0 };
            decoded.constant(u64::from((word >> 10) & 0xfff) << shift);
            pages[rd] = None;
        } else if word & 0x0a00_0000 == 0x0a00_0000 || word & 0x1c00_0000 == 0x1000_0000 {
            // Data processing with a register or immediate destination.
            pages[rd] = None;
        }
        // Any other load, and the second register of a load pair, ends a
        // page the register held.
        if (word >> 25) & 0b0101 == 0b0100 && (word >> 22) & 1 == 1 && word & 0x0400_0000 == 0 {
            pages[rd] = None;
            if word & 0x3800_0000 == 0x2800_0000 {
                pages[((word >> 10) & 31) as usize] = None;
            }
        }
        if let Flow::Conditional(Some(target)) | Flow::Jump(Some(target)) = flow {
            furthest = furthest.max(target);
        }
        after_stop = matches!(flow, Flow::Stop | Flow::Jump(_) | Flow::IndirectJump);
        let mut strict = Hash::new(b'a');
        strict.u32(masked);
        decoded.instructions.push(DecodedInstruction {
            address: pc,
            strict: strict.finish32(),
            loose,
            flow,
            short: false,
            length: 4,
        });
        if !known && ends_unknown_extent(flow, pc + 4, furthest) {
            break;
        }
    }
    if let Some((_, value)) = moving {
        decoded.constant(value);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Coverage {
    pub function_count: usize,
    pub instructions: usize,
    pub references: usize,
    pub constants: usize,
    pub strings: usize,
    /// Functions with no readable code byte.
    pub unreadable_functions: usize,
    /// Functions cut at the per-function byte bound.
    pub truncated_functions: usize,
    /// Functions with an encoding the decoder rejects.
    pub functions_with_invalid_code: usize,
    /// Functions whose end the index does not give.
    pub functions_of_guessed_extent: usize,
    /// Functions left out because a bound of the whole file was reached.
    pub skipped_functions: usize,
    /// Functions whose exception table says where an exception of theirs
    /// goes, or could not be read; those that could not.
    pub exception_tables: usize,
    pub unread_exception_tables: usize,
    /// Whether exception tables of this kind of image are read at all.
    pub exception_tables_compared: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct FeaturesHeader {
    pub profile: String,
    pub binary_id: String,
    pub function_index_id: String,
    pub format: String,
    pub architecture: String,
    pub coverage: Coverage,
    /// Thread-local variables by name, at their address in [`TLS_SPACE`].
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tls_names: Vec<(u64, String)>,
    /// An ELF image's import table proper (`.got`, `.got.plt`), where it
    /// gives one: an import slot outside it is a word of a record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub import_tables: Option<Vec<(u64, u64)>>,
    /// An ELF image's import slots with the import's name and the version
    /// the slot's entry asks for, empty where it asks for none (see
    /// `Image::elf_import_slot_versions`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub import_versions: Vec<(u64, String, String)>,
    /// The variables of other modules the loader copies into an x86-64 ELF
    /// executable, as (address, size, name, version), by address (see
    /// `Image::elf_copied_imports`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copied_imports: Vec<(u64, u64, String, String)>,
    /// Where the segments of such an executable lie, by address, when its
    /// base is fixed: a reference to any other address is a number the code
    /// holds (see `Layout::unmapped_near_copy`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub fixed_segments: Vec<(u64, u64)>,
    /// The lazy-binding PLT entries of an x86-64 ELF image that stand apart
    /// from its import stubs, with the import slot each binds where that is
    /// proven (see `Image::elf_lazy_plt_entries`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lazy_plt: Vec<(u64, Option<u64>)>,
    /// The `JUMP_SLOT` and `GLOB_DAT` slots of an x86-64 ELF image bound to
    /// a symbol it defines itself, with the name, the version, the
    /// symbol's address and how the loader looks it up (see
    /// `Image::elf_defined_slots`): what a lazy PLT entry that binds such
    /// a slot stands for, and what a call or a load through it reaches.
    #[serde(
        default,
        alias = "defined_jump_slots",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub defined_slots: Vec<crate::image::DefinedSlot>,
    /// The other GOT slots of an x86-64 ELF image that a call or a jump
    /// goes through and the loader fills with an address of the image
    /// itself (see `Image::elf_got_slots`), with that address.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub called_slots: Vec<(u64, u64)>,
    /// The slots of an x86-64 ELF image an indirect function's resolver
    /// fills, with the resolver's address (see
    /// `Image::elf_irelative_slots`), in the order the loader fills them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub irelative: Vec<(u64, u64)>,
    /// The indirect functions an x86-64 ELF image's symbols name, by their
    /// resolver's address (see `Image::elf_indirect_functions`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub indirect_functions: Vec<(u64, String)>,
    /// Not all the data that only data points to was read: an address data
    /// holds may have no place here though it has one in the image.
    #[serde(default)]
    pub places_cut: bool,
    /// The sections of an x86-64 ELF image that hold its PLT stubs (see
    /// `Image::elf_stub_ranges`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub stub_ranges: Vec<(u64, u64)>,
    /// The libraries an ELF image names as needed (`DT_NEEDED`), in order:
    /// which modules supply its imports.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub needed: Vec<String>,
    /// An ELF image without section headers: its executable segments.
    /// Data read there has no place (nothing says where it ends), so a
    /// read of it is not proven by where it lies.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub headerless_code: Vec<(u64, u64)>,
    /// Executable bytes of an ELF image the loader's own structures
    /// account for (see `Image::elf_loader_executable_bytes`).
    #[serde(default)]
    pub loader_executable_bytes: u64,
    /// The functions a program may replace in the C++ runtime whose code is
    /// that of the runtime's own (see `runtime::known_bodies`), sorted.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_bodies: Vec<u64>,
    /// The places with a slot that holds one of the C++ runtime's functions
    /// or objects, by address, access width and view (see [`RuntimePlace`]).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_places: Vec<RuntimePlace>,
    /// The names and versions of what those slots hold.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub runtime_names: Vec<String>,
}

/// A place with slots that hold what may be the C++ runtime's (see
/// `runtime::is_name`): what it holds but for how each of these slots is
/// bound, and that apart. A type's information names the runtime's class of
/// it by a symbol or by its address, as the runtime is linked.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub(crate) struct RuntimePlace {
    /// Its address, access width and view.
    pub at: (u64, u8, u16),
    /// As `Place::content`, with the name and the addend alone of what each
    /// of these slots holds.
    pub content: u64,
    pub slots: Vec<RuntimeSlot>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub(crate) struct RuntimeSlot {
    /// Its pointer, by its place in the list of the place's pointers; none
    /// where it holds what another module defines.
    pub pointer: Option<u32>,
    /// By its place in [`FeaturesHeader::runtime_names`].
    pub name: u32,
    /// The version the slot's entry asks for, in the same list, where it is
    /// bound by a symbol that has one.
    pub version: Option<u32>,
    /// Bound by a symbol's name, not directly to the image's own address.
    pub by_name: bool,
}

#[derive(Debug, Serialize, Deserialize)]
struct PartialHeader {
    profile: String,
    binary_id: String,
    function_index_id: String,
    next_function: usize,
    coverage: Coverage,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Function {
    pub address: u64,
    pub end: u64,
    pub token_start: u32,
    pub token_count: u32,
    pub reference_start: u32,
    pub reference_count: u32,
    pub constant_start: u32,
    pub constant_count: u32,
    // The graph counts are stored for readers of the file; the matcher
    // uses the shape hash.
    #[allow(dead_code)]
    pub blocks: u32,
    #[allow(dead_code)]
    pub edges: u32,
    #[allow(dead_code)]
    pub calls: u32,
    pub flags: u32,
    /// The strict tokens and which branches are short, which the tokens
    /// leave out. It only chooses pairs: functions that are the same code
    /// but for the distances of their jumps still tell apart by them.
    pub strict_hash: u64,
    pub shape_hash: u64,
}

/// The loaded features of one binary. Function ordinals are those of the
/// function index the features were built from.
pub(crate) struct Features {
    pub id: String,
    pub header: FeaturesHeader,
    pub functions: Vec<Function>,
    pub strict: Vec<u32>,
    pub loose: Vec<u32>,
    pub references: Vec<Reference>,
    pub constants: Vec<u64>,
    /// String addresses and content hashes, by address.
    pub strings: Vec<(u64, u64)>,
    /// Data the functions refer to, by address and access width.
    pub places: Vec<Place>,
    /// What the pointers stored in places point to.
    pub pointers: Vec<u64>,
    /// Code the functions go to outside every function, by address.
    pub pieces: Vec<Piece>,
    pub piece_references: Vec<Reference>,
    /// Itanium virtual tables the functions refer to.
    pub vtables: Vec<VTable>,
    pub vtable_slots: Vec<u64>,
    /// Where a jump table with no proven extent sends control outside the
    /// function that jumps through it, other than to a function's start, as
    /// a switch the analysis recovers reads it (on whatever it assumes: a
    /// landing only ever makes a row less certain): (function address,
    /// landing), sorted. See
    /// [`Features::landings_of`].
    pub table_landings: Vec<(u64, u64)>,
    /// What the functions' exception tables say, by ordinal: those whose
    /// table says something or cannot be read (see
    /// [`Features::exceptions_of`]).
    pub exceptions: Vec<Exceptions>,
    /// The functions those tables name.
    pub exception_targets: Vec<u32>,
}

/// An Itanium virtual table: the address an object's pointer holds (past
/// the offset to the top and the type information), the class it belongs
/// to by the content of the name its type information points to, and
/// its slots.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VTable {
    pub address: u64,
    /// Hash of the mangled class name.
    pub class: u64,
    pub offset_to_top: i64,
    pub slot_start: u32,
    pub slot_count: u32,
}

/// Code a function calls or jumps to that lies outside every function's
/// extent (a cold block with no unwind entry or symbol), decoded from
/// there to where control stops.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Piece {
    pub address: u64,
    /// Hash of its strict tokens (operands included), which do not depend
    /// on placement.
    pub code: u64,
    pub reference_start: u32,
    pub reference_count: u32,
}

/// A data place a function refers to and what it holds: for read-only
/// data, all it is compared by; for writable data, its initial bytes,
/// compared beside where it lies.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Place {
    pub address: u64,
    /// Hash of the bytes up to the next place, with each pointer left
    /// out; for a jump table, of the instruction ordinals its entries land
    /// on. A writable place's bytes are those the loader puts there, the
    /// file's bytes and then zeros up to its extent, the zeros that end
    /// them left out (see [`initial_bytes_end`]); its length is that of an
    /// object of known extent, and left out otherwise (see `open`).
    pub content: u64,
    pub pointer_start: u32,
    pub pointer_count: u32,
    pub jump_table: bool,
    /// A running program may write the place: its bytes are only where
    /// it starts.
    pub writable: bool,
    /// Bytes the referring instructions access at the address; zero when
    /// they take or index it.
    pub width: u8,
    /// Zero for what the image alone says of the place (its bytes, a data
    /// symbol's size), which every reference shares. Otherwise what the
    /// switch of one function makes of it (where the entries land, or how
    /// many its range check admits): only the references of that function
    /// carry the view, as its range check bounds no other reader.
    pub view: u16,
    /// The content covers the whole of what the referring code may read:
    /// the bytes it accesses, a string, a jump table, or, for an address
    /// taken or indexed, an object whose extent is known (a data symbol's
    /// size, an RTTI locator or type descriptor, an MSVC virtual table
    /// with its locator, the entries a switch's range check admits).
    /// Otherwise the bytes run to the next place, which may lie inside the
    /// same object, and equal content proves nothing of the rest.
    pub whole: bool,
    /// The extent is a data symbol's size alone: the content is whole on
    /// the assumption that code reads an object within its symbol's size.
    pub sized: bool,
    /// For a writable place that is not whole, the bytes to the next
    /// place: they are no length of the object's, so they are left out of
    /// `content`. The object may go on past the next place, which may be a
    /// part of it that other code reads: where the file holds bytes from
    /// there to the start of the next object known, or bytes that are not
    /// zero to the end of the section, this is a hash of them and of the
    /// length (see [`Rest`]). Two places whose open extents
    /// differ are not proven to hold the same (see `KeyContext::place`).
    /// For a place of the view
    /// [`FOLLOWED`], a hash of what the image holds from the last bound of
    /// an object before the address to the next behind it, or zero where no
    /// such data is compared by its bytes (only text not whole is). Zero
    /// otherwise.
    pub open: u64,
    /// The place reads as text up to its NUL: whole on the assumption
    /// that code reads text only up to its terminator, where zeros fill
    /// the rest of the place. In a read-only place the content is the
    /// text's key, as a string's is, whole or not: text one build proves
    /// whole and the other does not compares equal, and unproven.
    pub text: bool,
    /// Such text of 1 to 3 characters, which may as well be a small number.
    pub short: bool,
    /// The start of the object of known extent the address lies in, or the
    /// address itself where none does.
    pub object: u64,
}

impl Features {
    /// These features with the places of [`FeaturesHeader::runtime_places`]
    /// read as `bound` says of each slot: its number in what the place
    /// holds, and whether the slot keeps its pointer. A place of which
    /// `bound` says nothing for any slot stays as it is.
    pub fn rebound(&self, bound: &dyn Fn(&RuntimeSlot) -> Option<(u8, bool)>) -> Self {
        let mut places = self.places.clone();
        let mut pointers = self.pointers.clone();
        for row in &self.header.runtime_places {
            let says: Vec<_> = row.slots.iter().map(bound).collect();
            if says.iter().all(Option::is_none) {
                continue;
            }
            let Ok(at) = places
                .binary_search_by_key(&row.at, |place| (place.address, place.width, place.view))
            else {
                continue;
            };
            let place = &mut places[at];
            let mut hash = Hash::new(b'~');
            hash.u64(row.content);
            let mut left_out = Vec::new();
            for (slot, says) in row.slots.iter().zip(&says) {
                match says {
                    Some((number, keeps)) => {
                        hash.byte(*number);
                        if !keeps {
                            left_out.extend(slot.pointer);
                        }
                    }
                    // As it is bound.
                    None => {
                        hash.byte(u8::from(slot.by_name) | u8::from(slot.pointer.is_some()) << 1);
                        let version = slot.version.and_then(|version| self.runtime_name(version));
                        hash.bytes(version.unwrap_or_default().as_bytes());
                        hash.byte(0);
                    }
                }
            }
            place.content = hash.finish();
            if !left_out.is_empty() {
                let start = pointers.len();
                let kept = self.pointers_of(&self.places[at]).iter().enumerate();
                pointers.extend(
                    kept.filter(|(at, _)| !left_out.contains(&(*at as u32)))
                        .map(|(_, pointer)| *pointer),
                );
                place.pointer_start = start as u32;
                place.pointer_count = (pointers.len() - start) as u32;
            }
        }
        Self {
            places,
            pointers,
            id: self.id.clone(),
            header: self.header.clone(),
            functions: self.functions.clone(),
            strict: self.strict.clone(),
            loose: self.loose.clone(),
            references: self.references.clone(),
            constants: self.constants.clone(),
            strings: self.strings.clone(),
            pieces: self.pieces.clone(),
            piece_references: self.piece_references.clone(),
            vtables: self.vtables.clone(),
            vtable_slots: self.vtable_slots.clone(),
            table_landings: self.table_landings.clone(),
            exceptions: self.exceptions.clone(),
            exception_targets: self.exception_targets.clone(),
        }
    }

    /// The name or version of a slot of [`FeaturesHeader::runtime_places`].
    pub fn runtime_name(&self, number: u32) -> Option<&str> {
        let names = &self.header.runtime_names;
        names.get(number as usize).map(String::as_str)
    }

    pub fn strict_of(&self, function: &Function) -> &[u32] {
        &self.strict[function.token_start as usize..][..function.token_count as usize]
    }

    pub fn loose_of(&self, function: &Function) -> &[u32] {
        &self.loose[function.token_start as usize..][..function.token_count as usize]
    }

    pub fn references_of(&self, function: &Function) -> &[Reference] {
        &self.references[function.reference_start as usize..][..function.reference_count as usize]
    }

    pub fn constants_of(&self, function: &Function) -> &[u64] {
        &self.constants[function.constant_start as usize..][..function.constant_count as usize]
    }

    /// The place at `address` as a reference accesses it: `width` bytes
    /// at a time (zero: its address taken or indexed), through `view`.
    pub fn place_at(&self, address: u64, access: (u8, u16)) -> Option<&Place> {
        Some(&self.places[self.place_index(address, access)?])
    }

    /// Which of the places [`Self::place_at`] gives.
    pub fn place_index(&self, address: u64, (width, view): (u8, u16)) -> Option<usize> {
        self.places
            .binary_search_by_key(&(address, width, view), |place| {
                (place.address, place.width, place.view)
            })
            .ok()
    }

    /// The place a pointer in data to `address` names (see
    /// [`Self::pointed_index`]).
    pub fn place_pointed(&self, address: u64) -> Option<&Place> {
        Some(&self.places[self.pointed_index(address)?])
    }

    /// Which place a pointer in data to `address` names: the object it
    /// points into, where there is one (see [`INSIDE`]), or what every
    /// reference that takes the address reads there. Never what one
    /// instruction reads there, which is not all a pointer to it gives.
    /// `None` too where the place was not read for a limit.
    pub fn pointed_index(&self, address: u64) -> Option<usize> {
        if let Some(origin) = entire_object(address) {
            return self.place_index(origin, (0, ENTIRE));
        }
        let seen = self.place_index(address, (0, INSIDE));
        let seen = seen.or_else(|| self.place_index(address, (0, FOLLOWED)));
        seen.or_else(|| {
            let at = self.place_index(address, (0, 0))?;
            // Code takes the address, and the object around it was not read.
            let cut = self.header.places_cut && self.places[at].object != address;
            (!cut).then_some(at)
        })
    }

    /// Any place at `address`: the one every reference that takes the
    /// address shares, where there is one, as for every address data holds.
    pub fn place_any(&self, address: u64) -> Option<&Place> {
        Some(&self.places[self.any_index(address)?])
    }

    /// Which place [`Self::place_any`] gives.
    pub fn any_index(&self, address: u64) -> Option<usize> {
        let at = self.places.partition_point(|place| place.address < address);
        let place = self.places.get(at)?;
        (place.address == address).then_some(at)
    }

    pub fn pointers_of(&self, place: &Place) -> &[u64] {
        &self.pointers[place.pointer_start as usize..][..place.pointer_count as usize]
    }

    pub fn piece_at(&self, address: u64) -> Option<&Piece> {
        self.pieces
            .binary_search_by_key(&address, |piece| piece.address)
            .ok()
            .map(|at| &self.pieces[at])
    }

    /// The code each slot of a virtual table points to; zero for a slot
    /// the file leaves for the loader to fill.
    pub fn slots_of(&self, vtable: &VTable) -> &[u64] {
        &self.vtable_slots[vtable.slot_start as usize..][..vtable.slot_count as usize]
    }

    pub fn references_of_piece(&self, piece: &Piece) -> &[Reference] {
        &self.piece_references[piece.reference_start as usize..][..piece.reference_count as usize]
    }

    /// What the exception table of the function of `ordinal` says.
    pub fn exceptions_of(&self, ordinal: u32) -> Exceptions {
        self.exceptions
            .binary_search_by_key(&ordinal, |row| row.ordinal)
            .map_or_else(
                |_| Exceptions {
                    ordinal,
                    ..Exceptions::default()
                },
                |at| self.exceptions[at],
            )
    }

    /// The functions that table names, in the order it does.
    pub fn exception_targets_of(&self, ordinal: u32) -> &[u32] {
        let row = self.exceptions_of(ordinal);
        &self.exception_targets[row.target_start as usize..][..row.target_count as usize]
    }

    /// Where `function`'s jump tables with no proven extent land outside
    /// it (see [`Features::table_landings`]).
    pub fn landings_of(&self, function: &Function) -> impl Iterator<Item = u64> + '_ {
        let address = function.address;
        let start = self.table_landings.partition_point(|row| row.0 < address);
        self.table_landings[start..]
            .iter()
            .take_while(move |row| row.0 == address)
            .map(|row| row.1)
    }

    /// The function whose extent holds `address`, past its entry.
    pub fn function_holding(&self, address: u64) -> Option<u32> {
        let at = self
            .functions
            .partition_point(|function| function.address <= address);
        (0..at).rev().take(4).find_map(|ordinal| {
            let function = &self.functions[ordinal];
            (function.address < address && address < function.end).then_some(ordinal as u32)
        })
    }

    pub fn string_hash_at(&self, address: u64) -> Option<u64> {
        self.strings
            .binary_search_by_key(&address, |row| row.0)
            .ok()
            .map(|at| self.strings[at].1)
    }
}

fn u32s(bytes: &[u8]) -> Vec<u32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| u32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

fn open(loaded: nav_file::Loaded, binary_id: &str, function_index_id: &str) -> Result<Features> {
    let header: FeaturesHeader =
        serde_json::from_slice(loaded.section(0)).context("diff features header")?;
    ensure!(
        header.profile == FEATURES_PROFILE
            && header.binary_id == binary_id
            && header.function_index_id == function_index_id,
        "diff features belong to another profile, binary or function index"
    );
    let table = loaded.section(1);
    ensure!(
        table.len() % FUNC_BYTES == 0
            && table.len() / FUNC_BYTES == header.coverage.function_count
            && loaded.section(2).len() % 4 == 0
            && loaded.section(2).len() == loaded.section(3).len()
            && loaded.section(4).len() % REF_BYTES == 0
            && loaded.section(5).len() % 8 == 0
            && loaded.section(6).len() % STRING_BYTES == 0
            && loaded.section(7).len() % PLACE_BYTES == 0
            && loaded.section(8).len() % 8 == 0
            && loaded.section(9).len() % PIECE_BYTES == 0
            && loaded.section(10).len() % REF_BYTES == 0
            && loaded.section(11).len() % VTABLE_BYTES == 0
            && loaded.section(12).len() % 8 == 0
            && loaded.section(13).len().is_multiple_of(16)
            && loaded
                .section(14)
                .len()
                .is_multiple_of(exceptions::ROW_BYTES)
            && loaded.section(15).len().is_multiple_of(4),
        "diff feature tables do not match their header"
    );
    let strict = u32s(loaded.section(2));
    let loose = u32s(loaded.section(3));
    let reference_rows = |bytes: &[u8]| {
        bytes
            .chunks_exact(REF_BYTES)
            .map(|row| Reference::from_row(row).context("unknown reference kind"))
            .collect::<Result<Vec<_>>>()
    };
    let references = reference_rows(loaded.section(4))?;
    let piece_references = reference_rows(loaded.section(10))?;
    let pieces: Vec<Piece> = loaded
        .section(9)
        .chunks_exact(PIECE_BYTES)
        .map(|row| Piece {
            address: u64_at(row, 0),
            code: u64_at(row, 8),
            reference_start: u32_at(row, 16),
            reference_count: u32_at(row, 20),
        })
        .collect();
    let vtable_slots: Vec<u64> = loaded
        .section(12)
        .chunks_exact(8)
        .map(|chunk| u64_at(chunk, 0))
        .collect();
    let exceptions: Vec<Exceptions> = loaded
        .section(14)
        .as_chunks::<{ exceptions::ROW_BYTES }>()
        .0
        .iter()
        .map(|row| Exceptions::from_row(row))
        .collect();
    let exception_targets = u32s(loaded.section(15));
    ensure!(
        exceptions.is_sorted_by_key(|row| row.ordinal)
            && exceptions.iter().all(|row| {
                row.target_start as usize + row.target_count as usize <= exception_targets.len()
            })
            && exception_targets
                .iter()
                .all(|target| (*target as usize) < header.coverage.function_count),
        "diff feature exception rows are out of range"
    );
    let landing_rows = loaded.section(13);
    let table_landings: Vec<(u64, u64)> = (0..landing_rows.len() / 16)
        .map(|at| {
            (
                u64_at(landing_rows, at * 16),
                u64_at(landing_rows, at * 16 + 8),
            )
        })
        .collect();
    ensure!(
        table_landings.is_sorted(),
        "diff features table landings are out of order"
    );
    let vtables: Vec<VTable> = loaded
        .section(11)
        .chunks_exact(VTABLE_BYTES)
        .map(|row| VTable {
            address: u64_at(row, 0),
            class: u64_at(row, 8),
            offset_to_top: u64_at(row, 16) as i64,
            slot_start: u32_at(row, 24),
            slot_count: u32_at(row, 28),
        })
        .collect();
    ensure!(
        vtables.iter().all(|vtable| {
            (vtable.slot_start as usize)
                .checked_add(vtable.slot_count as usize)
                .is_some_and(|end| end <= vtable_slots.len())
        }),
        "diff feature virtual table is out of range"
    );
    ensure!(
        pieces
            .windows(2)
            .all(|pair| pair[0].address < pair[1].address)
            && pieces.iter().all(|piece| {
                (piece.reference_start as usize)
                    .checked_add(piece.reference_count as usize)
                    .is_some_and(|end| end <= piece_references.len())
            }),
        "diff feature piece table is not sorted or out of range"
    );
    let constants: Vec<u64> = loaded
        .section(5)
        .chunks_exact(8)
        .map(|chunk| u64_at(chunk, 0))
        .collect();
    let strings: Vec<(u64, u64)> = loaded
        .section(6)
        .chunks_exact(STRING_BYTES)
        .map(|row| (u64_at(row, 0), u64_at(row, 8)))
        .collect();
    ensure!(
        strings.windows(2).all(|pair| pair[0].0 < pair[1].0),
        "diff feature string table is not sorted"
    );
    let pointers: Vec<u64> = loaded
        .section(8)
        .chunks_exact(8)
        .map(|chunk| u64_at(chunk, 0))
        .collect();
    let places: Vec<Place> = loaded
        .section(7)
        .chunks_exact(PLACE_BYTES)
        .map(|row| Place {
            address: u64_at(row, 0),
            content: u64_at(row, 8),
            pointer_start: u32_at(row, 16),
            pointer_count: u32_at(row, 20),
            jump_table: u32_at(row, 24) & 1 != 0,
            writable: u32_at(row, 24) & 2 != 0,
            whole: u32_at(row, 24) & 4 != 0,
            sized: u32_at(row, 24) & 8 != 0,
            text: u32_at(row, 24) & 16 != 0,
            short: u32_at(row, 24) & 32 != 0,
            width: u32_at(row, 28) as u8,
            view: (u32_at(row, 28) >> 16) as u16,
            open: u64_at(row, 32),
            object: u64_at(row, 40),
        })
        .collect();
    ensure!(
        places.windows(2).all(|pair| {
            (pair[0].address, pair[0].width, pair[0].view)
                < (pair[1].address, pair[1].width, pair[1].view)
        }) && places.iter().all(|place| {
            (place.pointer_start as usize)
                .checked_add(place.pointer_count as usize)
                .is_some_and(|end| end <= pointers.len())
        }),
        "diff feature place table is not sorted or out of range"
    );
    let mut functions = Vec::with_capacity(table.len() / FUNC_BYTES);
    for row in table.chunks_exact(FUNC_BYTES) {
        let function = Function {
            address: u64_at(row, 0),
            end: u64_at(row, 8),
            token_start: u32_at(row, 16),
            token_count: u32_at(row, 20),
            reference_start: u32_at(row, 24),
            reference_count: u32_at(row, 28),
            constant_start: u32_at(row, 32),
            constant_count: u32_at(row, 36),
            blocks: u32_at(row, 40),
            edges: u32_at(row, 44),
            calls: u32_at(row, 48),
            flags: u32_at(row, 52),
            strict_hash: u64_at(row, 56),
            shape_hash: u64_at(row, 64),
        };
        let within = |start: u32, count: u32, total: usize| {
            (start as usize)
                .checked_add(count as usize)
                .is_some_and(|end| end <= total)
        };
        ensure!(
            within(function.token_start, function.token_count, strict.len())
                && within(
                    function.reference_start,
                    function.reference_count,
                    references.len()
                )
                && within(
                    function.constant_start,
                    function.constant_count,
                    constants.len()
                ),
            "diff feature function row is out of range"
        );
        ensure!(
            references[function.reference_start as usize..][..function.reference_count as usize]
                .iter()
                .all(|reference| reference.instruction <= function.token_count),
            "diff feature reference names an instruction outside its function"
        );
        functions.push(function);
    }
    Ok(Features {
        id: loaded.id.clone(),
        header,
        functions,
        strict,
        loose,
        references,
        constants,
        strings,
        places,
        pointers,
        pieces,
        piece_references,
        vtables,
        vtable_slots,
        table_landings,
        exceptions,
        exception_targets,
    })
}

pub(crate) enum Stored {
    Ready(Box<Features>),
    Absent,
}

impl Stored {
    pub fn is_absent(&self) -> bool {
        matches!(self, Self::Absent)
    }
}

#[cfg(windows)]
pub(super) fn read_local_cache(
    root: &Path,
    path: &Path,
    magic: &[u8; 8],
    max_bytes: u64,
) -> Result<ReadOutcome> {
    match nav_file::read_with_admission(path, magic, max_bytes, |opened| {
        crate::store::trust::admit_local_cached_file(root, path, opened)
    }) {
        Err(error) if error.is::<crate::store::trust::UnsafeLocalCache>() => {
            Ok(ReadOutcome::Absent)
        }
        result => result,
    }
}

#[cfg(not(windows))]
pub(super) fn read_local_cache(
    root: &Path,
    path: &Path,
    magic: &[u8; 8],
    max_bytes: u64,
) -> Result<ReadOutcome> {
    let _ = root;
    nav_file::read(path, magic, max_bytes)
}

/// Load the published features if they exist, verify, and were built for
/// this function index. A damaged file reads as absent and is rebuilt.
pub(crate) fn load(root: &Path, binary_id: &str, function_index_id: &str) -> Result<Stored> {
    let Ok(directory) = object_directory(root, binary_id, false) else {
        return Ok(Stored::Absent);
    };
    let path = directory.join(FILE_NAME);
    Ok(
        match read_local_cache(root, &path, MAGIC, MAX_FILE_BYTES)? {
            ReadOutcome::Loaded(loaded) => match open(loaded, binary_id, function_index_id) {
                Ok(features) => Stored::Ready(Box::new(features)),
                Err(_) => Stored::Absent,
            },
            ReadOutcome::Absent | ReadOutcome::Damaged(_) => Stored::Absent,
        },
    )
}

pub(crate) enum BuildOutcome {
    Ready(Box<Features>),
    /// The deadline passed. The fraction of functions decoded so far.
    Preparing(f64),
}

/// Where the code of `function` ends: the index's end, or the end its own
/// unwind row gives where only padding follows that, nops and then zeros.
/// gold fills the gap behind the last cold part so, and the index counts
/// the zeros to the function before them where no symbol gives a size,
/// since they decode as instructions.
fn code_end(image: &Image, function: &crate::function_index::Function) -> u64 {
    match image.unwind_facts().ranges.get(&function.address) {
        Some(&end)
            if function.address < end
                && end < function.end
                && function.end - end <= MAX_PADDING =>
        {
            let bytes = mapped_bytes(image, end, function.end);
            if bytes.len() as u64 != function.end - end {
                return function.end;
            }
            let mut decoder = Decoder::with_ip(64, &bytes, end, DecoderOptions::NONE);
            while bytes[decoder.position()..].iter().any(|byte| *byte != 0) {
                if decoder.decode().mnemonic() != Mnemonic::Nop {
                    return function.end;
                }
            }
            if decoder.can_decode() {
                end
            } else {
                function.end
            }
        }
        _ => function.end,
    }
}

#[derive(Default)]
struct Tables {
    functions: Vec<u8>,
    strict: Vec<u8>,
    loose: Vec<u8>,
    references: Vec<u8>,
    constants: Vec<u8>,
    /// Data targets already read: the string hash, or zero for no string.
    strings: Vec<u8>,
}

fn load_partial(
    root: &Path,
    directory: &Path,
    binary_id: &str,
    function_index_id: &str,
    function_count: usize,
) -> Option<(PartialHeader, Tables)> {
    let path = directory.join(PARTIAL_NAME);
    let ReadOutcome::Loaded(loaded) =
        read_local_cache(root, &path, PARTIAL_MAGIC, MAX_FILE_BYTES).ok()?
    else {
        return None;
    };
    let header: PartialHeader = serde_json::from_slice(loaded.section(0)).ok()?;
    (header.profile == FEATURES_PROFILE
        && header.binary_id == binary_id
        && header.function_index_id == function_index_id
        && header.coverage.function_count == function_count
        && header.next_function <= function_count
        && loaded.section(1).len() == header.next_function * FUNC_BYTES
        && loaded.section(2).len() % 4 == 0
        && loaded.section(2).len() == loaded.section(3).len()
        && loaded.section(4).len() % REF_BYTES == 0
        && loaded.section(5).len() % 8 == 0
        && loaded.section(6).len() % STRING_BYTES == 0)
        .then(|| {
            let tables = Tables {
                functions: loaded.section(1).to_vec(),
                strict: loaded.section(2).to_vec(),
                loose: loaded.section(3).to_vec(),
                references: loaded.section(4).to_vec(),
                constants: loaded.section(5).to_vec(),
                strings: loaded.section(6).to_vec(),
            };
            (header, tables)
        })
}

/// Build or continue the features of a verified image. With a `deadline`
/// the build stops at the first batch boundary after it, saves its state,
/// and returns [`BuildOutcome::Preparing`]. Every call decodes at least one
/// batch, so repeated calls finish.
pub(crate) fn build(
    root: &Path,
    binary_id: &str,
    image: &Image,
    index: &FunctionIndex,
    deadline: Option<Instant>,
) -> Result<BuildOutcome> {
    build_within(root, binary_id, image, index, deadline, MAX_FILE_BYTES)
}

/// [`build`] with a file of `max_bytes` at most.
fn build_within(
    root: &Path,
    binary_id: &str,
    image: &Image,
    index: &FunctionIndex,
    deadline: Option<Instant>,
    max_bytes: u64,
) -> Result<BuildOutcome> {
    let isa = Isa::for_format(&image.info.format, &image.info.architecture)
        .context("the diff has no decoder for this instruction set")?;
    let directory = object_directory(root, binary_id, true)?;
    let function_count = index.len();
    let (mut next, mut tables, mut coverage) = match load_partial(
        root,
        &directory,
        binary_id,
        index.index_id(),
        function_count,
    ) {
        Some((header, tables)) => (header.next_function, tables, header.coverage),
        None => (
            0,
            Tables::default(),
            Coverage {
                function_count,
                ..Coverage::default()
            },
        ),
    };
    // Data targets and what they read as: a string's content hash, or
    // `None`. Kept across a resumed build in the string section.
    let mut targets: HashMap<u64, Option<u64>> = tables
        .strings
        .chunks_exact(STRING_BYTES)
        .map(|row| {
            let hash = u64_at(row, 8);
            (u64_at(row, 0), (hash != 0).then_some(hash))
        })
        .collect();
    // What the file takes at least: every function's row, and the tables of
    // the functions decoded.
    let ensure_fits = |tables: &Tables| {
        let bytes = function_count * FUNC_BYTES
            + tables.strict.len()
            + tables.loose.len()
            + tables.references.len()
            + tables.constants.len();
        nav_file::ensure_fits(WHAT, bytes as u64, max_bytes)
    };
    ensure_fits(&tables)?;
    let mut decoder = FunctionDecoder::new(image, isa);
    while next < function_count {
        let batch_end = (next + BATCH_FUNCTIONS).min(function_count);
        for ordinal in next..batch_end {
            let function = index.function(ordinal);
            let over = tables.strict.len() / 4 >= MAX_INSTRUCTIONS
                || tables.references.len() / REF_BYTES >= MAX_REFERENCES;
            let decoded = if over {
                Decoded {
                    flags: flag::SKIPPED,
                    ..Decoded::default()
                }
            } else {
                decoder.decode(function.address, code_end(image, &function))
            };
            for (bit, counter) in [
                (flag::UNREADABLE, &mut coverage.unreadable_functions),
                (flag::TRUNCATED, &mut coverage.truncated_functions),
                (flag::INVALID, &mut coverage.functions_with_invalid_code),
                (
                    flag::EXTENT_GUESSED,
                    &mut coverage.functions_of_guessed_extent,
                ),
                (flag::SKIPPED, &mut coverage.skipped_functions),
            ] {
                if decoded.flags & bit != 0 {
                    *counter += 1;
                }
            }
            let (blocks, edges, calls, shape_hash) = shape(&decoded.blocks());
            let strict_hash = sequence_hash(
                decoded
                    .instructions
                    .iter()
                    .map(|row| row.strict ^ u32::from(row.short)),
            );
            let row = &mut tables.functions;
            row.extend_from_slice(&function.address.to_le_bytes());
            let end = function.address.saturating_add(decoded.bytes);
            row.extend_from_slice(&end.to_le_bytes());
            for value in [
                (tables.strict.len() / 4) as u32,
                decoded.instructions.len() as u32,
                (tables.references.len() / REF_BYTES) as u32,
                decoded.references.len() as u32,
                (tables.constants.len() / 8) as u32,
                decoded.constants.len() as u32,
                blocks,
                edges,
                calls,
                decoded.flags,
            ] {
                row.extend_from_slice(&value.to_le_bytes());
            }
            row.extend_from_slice(&strict_hash.to_le_bytes());
            row.extend_from_slice(&shape_hash.to_le_bytes());
            for instruction in &decoded.instructions {
                tables
                    .strict
                    .extend_from_slice(&instruction.strict.to_le_bytes());
                tables
                    .loose
                    .extend_from_slice(&instruction.loose.to_le_bytes());
            }
            for reference in &decoded.references {
                tables
                    .references
                    .extend_from_slice(&reference.target.to_le_bytes());
                tables
                    .references
                    .extend_from_slice(&reference.instruction.to_le_bytes());
                tables
                    .references
                    .extend_from_slice(&reference.packed().to_le_bytes());
                if reference.kind == RefKind::Data {
                    targets.entry(reference.target).or_insert_with(|| {
                        string_at(image, reference.target).map(|text| string_hash(&text).max(1))
                    });
                }
            }
            for constant in &decoded.constants {
                tables.constants.extend_from_slice(&constant.to_le_bytes());
            }
            coverage.instructions += decoded.instructions.len();
            coverage.references += decoded.references.len();
            coverage.constants += decoded.constants.len();
        }
        next = batch_end;
        ensure_fits(&tables)?;
        if next < function_count && deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            let header = PartialHeader {
                profile: FEATURES_PROFILE.to_owned(),
                binary_id: binary_id.to_owned(),
                function_index_id: index.index_id().to_owned(),
                next_function: next,
                coverage,
            };
            nav_file::write(
                &directory.join(PARTIAL_NAME),
                PARTIAL_MAGIC,
                WHAT,
                max_bytes,
                &[
                    &serde_json::to_vec(&header)?,
                    &tables.functions,
                    &tables.strict,
                    &tables.loose,
                    &tables.references,
                    &tables.constants,
                    &string_rows(&targets, true),
                ],
            )?;
            return Ok(BuildOutcome::Preparing(
                next as f64 / function_count.max(1) as f64,
            ));
        }
    }
    let (pieces, piece_references) = piece_rows(image, &mut decoder, &tables, &mut targets);
    short_strings(
        image,
        &decoder.layout,
        &[&tables.references, &piece_references],
        &mut targets,
    );
    let unproven_texts = whole_texts(image, &decoder.layout, index, &mut targets);
    let strings = string_rows(&targets, false);
    coverage.strings = strings.len() / STRING_BYTES;
    let (places, pointers, vtables, vtable_slots, table_landings, places_cut, runtime) = place_rows(
        image,
        index,
        &mut decoder,
        &mut tables,
        &piece_references,
        &targets,
        &unproven_texts,
    );
    let extents: Vec<(u64, u64)> = tables
        .functions
        .as_chunks::<FUNC_BYTES>()
        .0
        .iter()
        .map(|row| (u64_at(row, 0), u64_at(row, 8)))
        .collect();
    let (exception_rows, exception_targets) = exceptions::rows(
        image,
        &extents,
        &unread_exception_tables(image),
        &mut |ordinal| {
            let function = index.function(ordinal);
            decoder.decode(function.address, code_end(image, &function))
        },
    );
    coverage.exception_tables = exception_rows.len() / exceptions::ROW_BYTES;
    coverage.unread_exception_tables = exception_rows
        .as_chunks::<{ exceptions::ROW_BYTES }>()
        .0
        .iter()
        .filter(|row| Exceptions::from_row(*row).unread)
        .count();
    coverage.exception_tables_compared = exceptions::are_read(image);
    let header = FeaturesHeader {
        profile: FEATURES_PROFILE.to_owned(),
        binary_id: binary_id.to_owned(),
        function_index_id: index.index_id().to_owned(),
        format: image.info.format.clone(),
        architecture: image.info.architecture.clone(),
        coverage,
        tls_names: image
            .elf_tls(MAX_RELATIVE_RELOCATIONS)
            .map(|tls| {
                tls.names
                    .into_iter()
                    .map(|(offset, name)| (TLS_SPACE + offset, name))
                    .collect()
            })
            .unwrap_or_default(),
        import_tables: image.elf_import_table_ranges(),
        import_versions: image.elf_import_slot_versions(MAX_RELATIVE_RELOCATIONS),
        copied_imports: {
            let mut places = image.elf_copied_imports(MAX_RELATIVE_RELOCATIONS);
            places.sort_unstable();
            places
        },
        fixed_segments: decoder.layout.fixed_segments(),
        lazy_plt: image.elf_lazy_plt_entries(),
        defined_slots: image.elf_defined_slots(MAX_RELATIVE_RELOCATIONS),
        called_slots: called_slots(&decoder.slots, &tables, &piece_references),
        irelative: indirect_slots(image),
        indirect_functions: image.elf_indirect_functions(MAX_RELATIVE_RELOCATIONS),
        stub_ranges: image.elf_stub_ranges(),
        places_cut,
        needed: image.elf_needed_libraries().unwrap_or_default(),
        headerless_code: headerless_code(image),
        loader_executable_bytes: image.elf_loader_executable_bytes(),
        runtime_bodies: super::runtime::known_bodies(image, index),
        runtime_places: runtime.places,
        runtime_names: runtime.names,
    };
    nav_file::write(
        &directory.join(FILE_NAME),
        MAGIC,
        WHAT,
        max_bytes,
        &[
            &serde_json::to_vec(&header)?,
            &tables.functions,
            &tables.strict,
            &tables.loose,
            &tables.references,
            &tables.constants,
            &strings,
            &places,
            &pointers,
            &pieces,
            &piece_references,
            &vtables,
            &vtable_slots,
            &table_landings,
            &exception_rows,
            &exception_targets,
        ],
    )?;
    let _ = std::fs::remove_file(directory.join(PARTIAL_NAME));
    match load(root, binary_id, index.index_id())? {
        Stored::Ready(features) => Ok(BuildOutcome::Ready(features)),
        Stored::Absent => anyhow::bail!("diff features are unreadable after they were published"),
    }
}

/// The executable segments of an ELF image without section headers; empty
/// for any other image (see [`FeaturesHeader::headerless_code`]).
fn headerless_code(image: &Image) -> Vec<(u64, u64)> {
    if image.info.format != "elf" || !image.section_ranges().is_empty() {
        return Vec::new();
    }
    image
        .info
        .segments
        .iter()
        .filter(|segment| segment.executable && segment.memory_size != 0)
        .map(|segment| {
            (
                segment.address,
                segment.address.saturating_add(segment.memory_size),
            )
        })
        .collect()
}

/// Whether `address` holds data a running program does not write: a
/// segment that is neither writable nor executable, the part of a
/// writable one the loader makes read-only after relocating it, or a
/// read-only data section in an executable segment (see
/// [`Image::elf_data_in_code_ranges`]).
struct ReadOnly {
    ranges: Vec<(u64, u64)>,
    /// The read-only data sections that lie in executable segments.
    in_code: Vec<(u64, u64)>,
}

impl ReadOnly {
    fn new(image: &Image) -> Self {
        let mut ranges: Vec<(u64, u64)> = image
            .info
            .segments
            .iter()
            .filter(|segment| segment.memory_size != 0 && !segment.writable && !segment.executable)
            .map(|segment| {
                (
                    segment.address,
                    segment.address.saturating_add(segment.memory_size),
                )
            })
            .collect();
        if let Some(relro) = image.elf_relro_range() {
            ranges.push((relro.start, relro.end));
        }
        let in_code = image.elf_data_in_code_ranges();
        ranges.extend_from_slice(&in_code);
        ranges.sort_unstable();
        Self { ranges, in_code }
    }

    /// The end of the read-only data section in an executable segment
    /// that holds `address`.
    fn in_code_end(&self, address: u64) -> Option<u64> {
        self.in_code
            .iter()
            .find(|range| range.0 <= address && address < range.1)
            .map(|range| range.1)
    }

    /// The end of the read-only range holding `address`.
    fn end_of(&self, address: u64) -> Option<u64> {
        self.ranges
            .iter()
            .filter(|range| range.0 <= address && address < range.1)
            .map(|range| range.1)
            .max()
    }
}

/// Where in `pointers` (bytes) the list just appended at `start` is read
/// from. Places that run to the same end hold the same pointers from the
/// later start on, so a list of a place whose data runs to `run_end` that
/// ends the last one `stored` for that end is read from there. A table
/// whose entries only data points to is a place at each of them, and
/// storing each list apart takes the square of the table.
fn share_list(
    pointers: &mut Vec<u8>,
    start: usize,
    run_end: Option<u64>,
    stored: &mut HashMap<u64, Range<usize>>,
) -> Range<usize> {
    let list = start..pointers.len();
    let Some(end) = run_end.filter(|_| !list.is_empty()) else {
        return list;
    };
    if let Some(last) = stored.get(&end)
        && pointers[last.clone()].ends_with(&pointers[list.clone()])
    {
        pointers.truncate(start);
        return last.end - list.len()..last.end;
    }
    stored.insert(end, list.clone());
    list
}

/// Where the entries of a jump table at `table` land in the function
/// decoded as `decoded`: instruction ordinals, read while the entries
/// (32-bit offsets from the table or, given `image_base`, from the image
/// base, or 64-bit addresses) land on
/// instructions of the function. None unless two entries do.
fn jump_table(
    image: &Image,
    table: u64,
    decoded: &Decoded,
    image_base: Option<u64>,
) -> Option<Vec<u32>> {
    let ordinal = |address: u64| {
        decoded
            .instructions
            .binary_search_by_key(&address, |instruction| instruction.address)
            .ok()
            .map(|at| at as u32)
    };
    let bytes = image
        .read_mapped_prefix(table, MAX_TABLE_ENTRIES * 8)
        .ok()?
        .bytes;
    let relative: Vec<u32> = bytes
        .chunks_exact(4)
        .map_while(|entry| {
            let offset = i64::from(i32::from_le_bytes(entry.try_into().ok()?));
            ordinal(table.checked_add_signed(offset)?)
        })
        .take(MAX_TABLE_ENTRIES)
        .collect();
    let absolute: Vec<u32> = bytes
        .chunks_exact(8)
        .map_while(|entry| ordinal(u64::from_le_bytes(entry.try_into().ok()?)))
        .take(MAX_TABLE_ENTRIES)
        .collect();
    // 32-bit offsets from the image base, for a table the code indexes
    // from it.
    let based: Vec<u32> = image_base
        .map(|base| {
            bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map_while(|entry| {
                    ordinal(base.checked_add(u64::from(u32::from_le_bytes(*entry)))?)
                })
                .take(MAX_TABLE_ENTRIES)
                .collect()
        })
        .unwrap_or_default();
    let best = [absolute, relative, based]
        .into_iter()
        .fold(Vec::new(), |best, next| {
            if next.len() > best.len() { next } else { best }
        });
    (best.len() >= 2).then_some(best)
}

/// Whether a reference of this kind names data: an address read or
/// computed, or the slot a call or jump goes through (a jump table).
/// The pieces of code the functions go to outside every function's
/// extent, and what those pieces go to in turn (see [`Piece`]), with
/// their references; data the pieces refer to joins `targets`.
fn piece_rows(
    image: &Image,
    decoder: &mut FunctionDecoder<'_>,
    tables: &Tables,
    targets: &mut HashMap<u64, Option<u64>>,
) -> (Vec<u8>, Vec<u8>) {
    let mut extents: Vec<(u64, u64)> = tables
        .functions
        .chunks_exact(FUNC_BYTES)
        .map(|row| (u64_at(row, 0), u64_at(row, 8)))
        .collect();
    extents.sort_unstable();
    let mut furthest = Vec::with_capacity(extents.len());
    let mut end = 0;
    for extent in &extents {
        end = end.max(extent.1);
        furthest.push(end);
    }
    let outside = |address: u64| {
        let at = extents.partition_point(|extent| extent.0 <= address);
        image.is_executable_address(address)
            && extents
                .get(at.wrapping_sub(1))
                .is_none_or(|extent| extent.0 != address)
            && (at == 0 || furthest[at - 1] <= address)
    };
    let goes_to = |row: &[u8]| {
        matches!(
            RefKind::from_u32(u32_at(row, 12) & KIND_MASK),
            Some(RefKind::Call | RefKind::Jump)
        )
        .then(|| u64_at(row, 0))
    };
    let mut starts: Vec<u64> = tables
        .references
        .chunks_exact(REF_BYTES)
        .filter_map(goes_to)
        .filter(|target| outside(*target))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    let mut seen: std::collections::HashSet<u64> = starts.iter().copied().collect();
    let mut queue = starts.clone();
    let mut rows: Vec<(u64, u64, Vec<u8>)> = Vec::new();
    while let Some(start) = queue.pop() {
        if rows.len() >= MAX_PIECES {
            break;
        }
        // A piece ends where the next function or piece starts.
        let next_function = extents
            .get(extents.partition_point(|extent| extent.0 <= start))
            .map_or(u64::MAX, |extent| extent.0);
        let next_piece = starts
            .get(starts.partition_point(|piece| *piece <= start))
            .copied()
            .unwrap_or(u64::MAX);
        let decoded = decoder.decode_piece(start, next_function.min(next_piece));
        let code = sequence_hash(decoded.instructions.iter().map(|row| row.strict));
        let mut references = Vec::with_capacity(decoded.references.len() * REF_BYTES);
        for reference in &decoded.references {
            references.extend_from_slice(&reference.target.to_le_bytes());
            references.extend_from_slice(&reference.instruction.to_le_bytes());
            references.extend_from_slice(&reference.packed().to_le_bytes());
            match reference.kind {
                RefKind::Data => {
                    targets.entry(reference.target).or_insert_with(|| {
                        string_at(image, reference.target).map(|text| string_hash(&text).max(1))
                    });
                }
                RefKind::Call | RefKind::Jump
                    if outside(reference.target) && seen.insert(reference.target) =>
                {
                    queue.push(reference.target);
                }
                _ => {}
            }
        }
        rows.push((start, code, references));
    }
    rows.sort_unstable_by_key(|row| row.0);
    let (mut pieces, mut piece_references) = (Vec::new(), Vec::new());
    for (address, code, references) in rows {
        pieces.extend_from_slice(&address.to_le_bytes());
        pieces.extend_from_slice(&code.to_le_bytes());
        pieces.extend_from_slice(&((piece_references.len() / REF_BYTES) as u32).to_le_bytes());
        pieces.extend_from_slice(&((references.len() / REF_BYTES) as u32).to_le_bytes());
        piece_references.extend_from_slice(&references);
    }
    (pieces, piece_references)
}

fn holds_data(kind: RefKind) -> bool {
    matches!(kind, RefKind::Data | RefKind::SlotCall | RefKind::SlotJump)
}

/// How many of a writable place's `bytes` to hash before the zeros that
/// end it, which its length (an object's known extent) then stands for: up to
/// its last byte that is not zero. The loader fills a writable section
/// with zeros past the bytes its file holds, so zeros the file holds (a
/// section's file bytes rounded up to the file alignment) hash as the
/// zeros it fills. A slot a pointer or a symbol's name fills (`holds`) is
/// kept whole, as its bytes are not what it holds.
fn initial_bytes_end(target: u64, bytes: &[u8], holds: impl Fn(u64, &[u8]) -> bool) -> usize {
    let mut end = bytes
        .iter()
        .rposition(|byte| *byte != 0)
        .map_or(0, |at| at + 1);
    // The 8-byte slots past `end` that lie whole in `bytes`, from the last.
    let first = (target + end as u64) & !7;
    let mut slot = (target + bytes.len() as u64).saturating_sub(8) & !7;
    while slot >= first && slot >= target {
        let at = (slot - target) as usize;
        if at + 8 <= bytes.len() && holds(slot, &bytes[at..at + 8]) {
            end = end.max(at + 8);
            break;
        }
        if slot < 8 {
            break;
        }
        slot -= 8;
    }
    end
}

/// See [`FeaturesHeader::called_slots`].
fn called_slots(slots: &Slots, tables: &Tables, piece_references: &[u8]) -> Vec<(u64, u64)> {
    if slots.got.is_empty() {
        return Vec::new();
    }
    let mut called: Vec<(u64, u64)> = reference_rows(tables, piece_references)
        .iter()
        .filter(|reference| matches!(reference.kind, RefKind::SlotCall | RefKind::SlotJump))
        .filter(|reference| !slots.named.contains_key(&reference.target))
        .filter_map(|reference| Some((reference.target, *slots.got.get(&reference.target)?)))
        .collect();
    called.sort_unstable();
    called.dedup();
    called
}

/// The references of the functions' and the pieces' rows.
fn reference_rows(tables: &Tables, piece_references: &[u8]) -> Vec<Reference> {
    tables
        .references
        .chunks_exact(REF_BYTES)
        .chain(piece_references.chunks_exact(REF_BYTES))
        .filter_map(Reference::from_row)
        .collect()
}

/// Every place a reference, a string or a data name starts, and every
/// bound of a section or of an object the image's own tables describe
/// (see `Image::data_object_bounds`), in order: a place ends at the next
/// one. A bound only ever ends a place sooner, at the edge of an object
/// that lies apart from it.
fn place_starts(
    image: &Image,
    index: &FunctionIndex,
    references: &[Reference],
    strings: &HashMap<u64, Option<u64>>,
) -> Vec<u64> {
    let mut starts: Vec<u64> = references
        .iter()
        .filter(|reference| holds_data(reference.kind))
        .map(|reference| reference.target)
        .chain(strings.keys().copied())
        .chain(
            image
                .section_ranges()
                .iter()
                .flat_map(|range| [range.0, range.1]),
        )
        .chain((0..index.name_count()).filter_map(|ordinal| {
            let name = index.name(ordinal);
            (name.kind == crate::function_index::NameKind::Data).then_some(name.address)
        }))
        .chain(image.data_object_bounds(MAX_RELATIVE_RELOCATIONS))
        .collect();
    starts.sort_unstable();
    starts.dedup();
    starts
}

/// Where the image proves an object starts or ends, for the zeros after
/// text (see [`text_tail`]): the bounds of its sections, its data names,
/// and the bounds of the objects its own tables describe (see
/// `Image::data_object_bounds`), but for a name or bound strictly inside
/// an object of a size the image gives (an alias or a label within it).
/// A reference, of any width, says where code or data reads, which may
/// be inside an object: never where one starts.
fn object_bounds(image: &Image, index: &FunctionIndex) -> Vec<u64> {
    let objects = image.data_objects(MAX_RELATIVE_RELOCATIONS);
    let mut reach = Vec::with_capacity(objects.len());
    let mut furthest = 0;
    for object in &objects {
        furthest = furthest.max(object.1);
        reach.push(furthest);
    }
    let inside = |address: u64| {
        let before = objects.partition_point(|object| object.0 < address);
        before > 0 && reach[before - 1] > address
    };
    let mut bounds: Vec<u64> = (0..index.name_count())
        .filter_map(|ordinal| {
            let name = index.name(ordinal);
            (name.kind == crate::function_index::NameKind::Data).then_some(name.address)
        })
        .chain(image.data_object_bounds(MAX_RELATIVE_RELOCATIONS))
        .filter(|address| !inside(*address))
        .chain(
            image
                .section_ranges()
                .iter()
                .flat_map(|range| [range.0, range.1]),
        )
        .collect();
    bounds.sort_unstable();
    bounds.dedup();
    bounds
}

/// Where the image proves an object of the source starts: its sections and
/// the data it names, but for a name inside an object of a known size. Text
/// at another address may be a part of an object, whose reader may look back.
fn object_starts(image: &Image, index: &FunctionIndex) -> std::collections::HashSet<u64> {
    let objects = image.data_objects(MAX_RELATIVE_RELOCATIONS);
    let bounds = object_bounds(image, index);
    (0..index.name_count())
        .map(|ordinal| index.name(ordinal))
        .filter(|name| name.kind == crate::function_index::NameKind::Data)
        .map(|name| name.address)
        .chain(objects.iter().map(|object| object.0))
        .filter(|address| bounds.binary_search(address).is_ok())
        .chain(image.section_ranges().iter().map(|range| range.0))
        .collect()
}

/// Most bytes between two bounds of objects that are compared for text in
/// between of which nothing says what object it is in.
const MAX_GAP_BYTES: u64 = 1 << 16;

/// The first of `bounds` (sorted) after `address`.
fn next_after(bounds: &[u64], address: u64) -> Option<u64> {
    bounds
        .get(bounds.partition_point(|bound| *bound <= address))
        .copied()
}

/// The number of bytes from the end of the text at `address` (its
/// terminator included) up to `next`, where an object starts (see
/// [`whole_texts`]), or the end of its
/// read-only range where no start follows, when every one of them is
/// zero: then the text is all the place holds, and code that reads the
/// place as a table of any width reads it, its terminator and zeros.
/// Otherwise (bytes that are not zero follow, as they do where a table
/// of small numbers begins with bytes that read as text) the text is not
/// the place, which compares as any other does. A place start inside the
/// text (a string another's tail shares) leaves no bytes after it.
fn text_tail(
    image: &Image,
    layout: &Layout,
    next: Option<u64>,
    address: u64,
    text: &str,
) -> Option<u64> {
    let length = text.len() as u64;
    let narrow = image
        .read_mapped_prefix(address, text.len() + 1)
        .ok()
        .is_some_and(|read| {
            read.bytes.len() == text.len() + 1
                && read.bytes[..text.len()] == *text.as_bytes()
                && read.bytes[text.len()] == 0
        });
    let end = address.checked_add(if narrow {
        length + 1
    } else {
        2 * text.chars().count() as u64 + 2
    })?;
    let next = match next {
        Some(next) => next,
        None => ReadOnly::new(image).end_of(address)?,
    };
    if next <= end {
        return Some(0);
    }
    let tail = next - end;
    // The first byte that is not zero, read at most so far: zeros all the
    // way to a bound further on are not read, and do not make text whole.
    let length = usize::try_from(tail)
        .unwrap_or(usize::MAX)
        .min(crate::image::MAX_MAPPED_BYTE_READ);
    let read = image.read_mapped_prefix(end, length).ok()?;
    if read.bytes.len() != length {
        return None;
    }
    let Some(first) = read.bytes.iter().position(|byte| *byte != 0) else {
        return (length as u64 == tail).then_some(tail);
    };
    // The zeros may end at an MSVC virtual table: the word before its
    // slots, which a base relocation patches to point to the class's
    // complete object locator, then its first slot, patched too, pointing
    // into code. Nothing else holds a locator's address. The word and the
    // slots are the table's, and its place, wherever code or data takes
    // its address, compares the word by what the locator says (see
    // `place_rows`).
    let word = |slot: u64| -> Option<u64> {
        let relocated = layout.relocated.as_ref()?;
        (relocated.get(&slot) == Some(&8)).then_some(())?;
        let bytes: [u8; 8] = mapped_bytes(image, slot, slot.checked_add(8)?)
            .try_into()
            .ok()?;
        Some(u64::from_le_bytes(bytes))
    };
    let slot = (end + first as u64) & !7;
    (slot >= end
        && image.info.format == "pe"
        && image.info.architecture == "x86_64"
        && word(slot + 8).is_some_and(|function| image.is_executable_address(function))
        && word(slot).is_some_and(|locator| {
            locator_material(image, image.base_and_tls().0, locator).is_some()
        }))
    .then_some(slot - end)
}

/// Text's key: its bytes up to the terminator. The zeros after whole
/// text (see [`text_tail`]) are where the next object starts, not text:
/// whether they are all the place holds decides whether the text is
/// whole, and text that is not keeps the same key, unproven, so that the
/// same text compares equal whichever build proves it whole.
fn text_key(text: &str) -> u64 {
    let mut hash = Hash::new(b'T');
    hash.bytes(text.as_bytes());
    hash.finish().max(1)
}

/// Keeps as strings only the targets whose text is all their place holds
/// (see [`text_tail`]) and, in read-only data, starts where an object does
/// (see [`object_starts`]), keyed by that text; the rest are places, and
/// those that read as text are returned with their text's key.
fn whole_texts(
    image: &Image,
    layout: &Layout,
    index: &FunctionIndex,
    targets: &mut HashMap<u64, Option<u64>>,
) -> HashMap<u64, u64> {
    let bounds = object_bounds(image, index);
    let texts: Vec<(u64, String)> = targets
        .iter()
        .filter(|(_, key)| key.is_some())
        .filter_map(|(address, _)| {
            string_at(image, *address)
                .or_else(|| short_string_at(image, *address))
                .map(|text| (*address, text))
        })
        .collect();
    for key in targets.values_mut() {
        *key = None;
    }
    // The zeros after text end only at a bound: never at other text, for
    // texts back to back are as much the rows of one array of fixed-width
    // strings, read by index, as strings of their own.
    let starts = object_starts(image, index);
    let read_only = ReadOnly::new(image);
    let mut unproven = HashMap::new();
    for (address, text) in texts {
        let next = next_after(&bounds, address);
        if (starts.contains(&address) || read_only.end_of(address).is_none())
            && text_tail(image, layout, next, address, &text).is_some()
        {
            targets.insert(address, Some(text_key(&text)));
        } else {
            unproven.insert(address, text_key(&text));
        }
    }
    unproven
}

/// The addresses in code that control may reach though no instruction names
/// them: the landing pads of an ELF image's exception tables, and what a
/// pointer in the image's bytes or a relative relocation holds (the address
/// of a label). `None` where they are not all read.
fn hidden_entries(image: &Image) -> Option<Vec<u64>> {
    const PIECE: u64 = 1 << 20;
    // Exception tables no unwind index leads to: their landing pads are
    // not read.
    if image.info.format == "elf"
        && image.unwind_index_rows().ok()?.is_empty()
        && image.has_section(b".gcc_except_table")?
    {
        return None;
    }
    let mut entries: Vec<u64> = image
        .elf_x64_call_site_tables()
        .values()
        .flat_map(|table| table.rows.iter().filter_map(|row| row.landing_pad))
        .collect();
    if image.info.format == "elf" {
        let (rows, more) = image
            .elf_relative_relocations(MAX_RELATIVE_RELOCATIONS)
            .ok()?;
        if more {
            return None;
        }
        entries.extend(
            rows.into_iter()
                .map(|(_, held)| held)
                .filter(|held| image.is_executable_address(*held)),
        );
    }
    let code: Vec<(u64, u64)> = image
        .info
        .segments
        .iter()
        .filter(|segment| segment.executable)
        .map(|segment| {
            (
                segment.address,
                segment.address.saturating_add(segment.memory_size),
            )
        })
        .collect();
    for segment in &image.info.segments {
        let size = segment.file_size.min(segment.memory_size);
        let end = segment.address.saturating_add(size);
        let mut at = segment.address.next_multiple_of(8);
        while at < end {
            let next = at.saturating_add(PIECE).min(end);
            for word in mapped_bytes(image, at, next).as_chunks::<8>().0 {
                let held = u64::from_le_bytes(*word);
                if code
                    .iter()
                    .any(|(start, end)| *start <= held && held < *end)
                {
                    entries.push(held);
                }
            }
            at = next;
        }
    }
    entries.sort_unstable();
    entries.dedup();
    Some(entries)
}

/// The code of an ELF image whose exception tables are not read, by the
/// unwind index's rows: each up to the next row. An exception may enter it
/// at places [`hidden_entries`] does not have.
fn unread_handlers(image: &Image) -> Vec<(u64, u64)> {
    if image.info.format != "elf" {
        return Vec::new();
    }
    let rows = image.unwind_index_rows().unwrap_or_default();
    let facts = image.unwind_facts();
    let tables = image.elf_x64_call_site_tables();
    let ends = rows.iter().skip(1).map(|(start, _)| *start);
    rows.iter()
        .zip(ends.chain([u64::MAX]))
        .filter(|((start, _), _)| {
            !(facts.ranges.contains_key(start)
                && (facts.without_handlers.contains(start) || tables.contains_key(start)))
        })
        .map(|((start, _), end)| (*start, end))
        .collect()
}

/// The code of an ELF image whose exception tables are not read: that of
/// [`unread_handlers`], and all of it where no unwind index leads to the
/// tables there are.
fn unread_exception_tables(image: &Image) -> Vec<(u64, u64)> {
    if image.info.format == "elf"
        && image.unwind_index_rows().is_ok_and(|rows| rows.is_empty())
        && image.has_section(b".gcc_except_table") != Some(false)
    {
        return vec![(0, u64::MAX)];
    }
    unread_handlers(image)
}

/// `count` little-endian 32-bit words at `at`, when all are mapped.
fn pe_words(image: &Image, at: u64, count: u64) -> Option<Vec<u32>> {
    let bytes = mapped_bytes(image, at, at.checked_add(count * 4)?);
    (bytes.len() as u64 == count * 4).then(|| {
        bytes
            .as_chunks::<4>()
            .0
            .iter()
            .map(|word| u32::from_le_bytes(*word))
            .collect()
    })
}

/// An MSVC type descriptor's decorated name, 16 bytes in, with its NUL.
pub(super) fn type_name(image: &Image, descriptor: u64) -> Option<Vec<u8>> {
    let start = descriptor.checked_add(16)?;
    let name = mapped_bytes(image, start, start.saturating_add(MAX_STRING_BYTES as u64));
    let end = name.iter().position(|byte| *byte == 0)?;
    (end >= 2 && name[0] == b'.' && name[..end].iter().all(u8::is_ascii_graphic))
        .then(|| name[..=end].to_vec())
}

/// What an MSVC x64 complete object locator at `target` says, in an
/// image whose base is `base`: where the subobject lies in the complete
/// object (its offset and constructor displacement), the type's
/// decorated name, and its class hierarchy (attributes, then each base
/// class's name, contained bases, displacements and attributes). Its own
/// fields are addresses relative to the image base, which move with the
/// data; what they lead to does not.
pub(super) fn locator_material(image: &Image, base: u64, target: u64) -> Option<Vec<u8>> {
    locator_end(image, base, target)?;
    let locator = pe_words(image, target, 6)?;
    let mut material = Vec::new();
    material.extend_from_slice(&locator[1].to_le_bytes());
    material.extend_from_slice(&locator[2].to_le_bytes());
    material.extend_from_slice(&type_name(image, base.checked_add(u64::from(locator[3]))?)?);
    let hierarchy = pe_words(image, base.checked_add(u64::from(locator[4]))?, 4)?;
    let count = hierarchy[2];
    if !(1..=MAX_BASE_CLASSES).contains(&count) {
        return None;
    }
    for field in &hierarchy[..3] {
        material.extend_from_slice(&field.to_le_bytes());
    }
    let array = base.checked_add(u64::from(hierarchy[3]))?;
    for rva in pe_words(image, array, u64::from(count))? {
        // pTypeDescriptor, numContainedBases, the member displacement
        // (mdisp, pdisp, vdisp), attributes, pClassDescriptor.
        let class = pe_words(image, base.checked_add(u64::from(rva))?, 7)?;
        material.extend_from_slice(&type_name(image, base.checked_add(u64::from(class[0]))?)?);
        for field in &class[1..6] {
            material.extend_from_slice(&field.to_le_bytes());
        }
    }
    Some(material)
}

/// Where an MSVC x64 complete object locator at `target` ends, in an
/// image whose base is `base`: its signature is 1, its last field is its
/// own address relative to the image base, its type descriptor's name
/// starts `.?A` and its class hierarchy lies in the image.
pub(super) fn locator_end(image: &Image, base: u64, target: u64) -> Option<u64> {
    let bytes = mapped_bytes(image, target, target.checked_add(24)?);
    if bytes.len() != 24 {
        return None;
    }
    let field = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
    let mapped = |at: u64, len: u64| {
        let bytes = mapped_bytes(image, at, at.checked_add(len)?);
        (bytes.len() as u64 == len).then_some(bytes)
    };
    let type_name = base.checked_add(u64::from(field(12)))?.checked_add(16)?;
    (field(0) == 1
        && u64::from(field(20)) == target.checked_sub(base)?
        && mapped(type_name, 3)?.as_slice() == b".?A"
        && mapped(base.checked_add(u64::from(field(16)))?, 4).is_some())
    .then_some(target + 24)
}

/// The sections [`place_rows`] gives: places, their pointers, virtual
/// tables, their slots and table landings; whether data that only data
/// points to was left out; and the slots that hold the C++ runtime's.
type PlaceSections = (
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    Vec<u8>,
    bool,
    RuntimeRows,
);

/// The slots of places that hold what may be the C++ runtime's (see
/// [`RuntimePlace`]).
struct RuntimeRows {
    /// What the image's tables name so, by address, one name for each.
    at: BTreeMap<u64, String>,
    places: Vec<RuntimePlace>,
    names: Vec<String>,
    numbers: HashMap<String, u32>,
}

impl RuntimeRows {
    fn new(image: &Image, index: &FunctionIndex) -> Self {
        let mut at: BTreeMap<u64, String> = BTreeMap::new();
        if image.info.format == "elf" {
            for ordinal in 0..index.name_count() {
                let name = index.name(ordinal);
                if matches!(name.kind, NameKind::Function | NameKind::Data)
                    && name.inferred_from.is_none()
                    && super::runtime::is_name(name.name)
                    && at
                        .get(&name.address)
                        .is_none_or(|known| name.name < known.as_str())
                {
                    at.insert(name.address, name.name.to_owned());
                }
            }
        }
        Self {
            at,
            places: Vec::new(),
            names: Vec::new(),
            numbers: HashMap::new(),
        }
    }

    fn number(&mut self, name: &str) -> u32 {
        if let Some(number) = self.numbers.get(name) {
            return *number;
        }
        let number = self.names.len() as u32;
        self.names.push(name.to_owned());
        self.numbers.insert(name.to_owned(), number);
        number
    }

    /// A slot a relocation binds to `symbol`, where that may be the
    /// runtime's.
    fn by_symbol(
        &mut self,
        symbol: &crate::image::NamedSlot,
        pointer: Option<u32>,
    ) -> Option<RuntimeSlot> {
        super::runtime::is_name(&symbol.name).then(|| RuntimeSlot {
            pointer,
            name: self.number(&symbol.name),
            version: symbol.version.as_deref().map(|name| self.number(name)),
            by_name: true,
        })
    }

    /// A slot that holds an address of the image's own, where that is one
    /// of what may be the runtime's or lies in it, the object that starts
    /// at `around`: the slot, the name, and how far into it.
    fn by_address(
        &mut self,
        address: u64,
        around: Option<u64>,
        pointer: u32,
    ) -> Option<(RuntimeSlot, String, u64)> {
        let start = if self.at.contains_key(&address) {
            address
        } else {
            around?
        };
        let name = self.at.get(&start)?.clone();
        let slot = RuntimeSlot {
            pointer: Some(pointer),
            name: self.number(&name),
            version: None,
            by_name: false,
        };
        Some((slot, name, address - start))
    }
}

/// A slot at `at` in a place that a relocation binds to a symbol by name.
fn symbol_in(hash: &mut Hash, at: usize, symbol: &crate::image::NamedSlot) {
    hash.byte(b'$');
    hash.u32(at as u32);
    hash.bytes(symbol.name.as_bytes());
    hash.byte(0);
    if let Some(version) = &symbol.version {
        hash.bytes(version.as_bytes());
    }
    hash.byte(0);
    hash.u64(symbol.addend as u64);
    hash.byte(u8::from(symbol.defined));
}

/// The place table and its pointers: every data target of a function
/// that is not a string, with what it holds.
/// What one function's switch says of a table (see [`Place::view`]).
#[derive(Debug, PartialEq, Eq)]
enum TableView {
    /// A jump table: where its entries land in the function, the starts of
    /// the functions it goes to outside it, and whether the entries are
    /// `all` the switch admits.
    Jump {
        landing: Vec<u32>,
        outside: Vec<u64>,
        all: bool,
    },
    /// A table of byte indices into a jump table, up to this address.
    Bytes(u64),
    /// Writable data the function accesses up to this address and no
    /// further (see [`super::address_reads`]).
    Accessed(u64),
}

/// A switch the analysis proves from its bytes.
struct ProvenSwitch {
    jump: u64,
    entries: Vec<(u32, u64)>,
    /// The table may be an array the source defines.
    source: bool,
}

/// Whether the instruction at ordinal `at` reads memory (and does not only
/// take its address) and every instruction from it to the jump at ordinal
/// `jump` runs on to the next.
fn loads_before_jump(image: &Image, decoded: &Decoded, at: u32, jump: u32) -> bool {
    let Some(between) = decoded.instructions.get(at as usize..jump as usize) else {
        return false;
    };
    let Some(first) = between.first() else {
        return false;
    };
    let bytes = mapped_bytes(image, first.address, first.address + 15);
    let mut decoder = Decoder::with_ip(64, &bytes, first.address, DecoderOptions::NONE);
    let load = decoder.decode();
    matches!(
        load.mnemonic(),
        Mnemonic::Mov | Mnemonic::Movzx | Mnemonic::Movsx | Mnemonic::Movsxd
    ) && load.op0_kind() == OpKind::Register
        && load.op1_kind() == OpKind::Memory
        && between
            .iter()
            .all(|instruction| instruction.flow == Flow::Next)
}

/// The ordinal of the load a jump through a register takes its target
/// from, in the straight line before it: the table read the jump's range
/// check bounds.
fn jump_load(image: &Image, decoded: &Decoded, jump: u32) -> Option<u32> {
    const MAX_BETWEEN: u32 = 16;
    let instruction = |ordinal: u32| {
        let address = decoded.instructions.get(ordinal as usize)?.address;
        let bytes = mapped_bytes(image, address, address + 15);
        let mut decoder = Decoder::with_ip(64, &bytes, address, DecoderOptions::NONE);
        Some(decoder.decode())
    };
    let through = instruction(jump)?;
    if through.op0_kind() != OpKind::Register {
        return None;
    }
    let register = through.op0_register().full_register();
    let mut info = iced_x86::InstructionInfoFactory::new();
    for ordinal in (jump.saturating_sub(MAX_BETWEEN)..jump).rev() {
        if decoded.instructions[ordinal as usize].flow != Flow::Next {
            return None;
        }
        let before = instruction(ordinal)?;
        let written = info.info(&before).used_registers().iter().any(|used| {
            used.register().full_register() == register
                && !matches!(
                    used.access(),
                    iced_x86::OpAccess::Read | iced_x86::OpAccess::CondRead
                )
        });
        if written {
            return (before.mnemonic() == Mnemonic::Mov
                && before.op0_kind() == OpKind::Register
                && before.op0_register() == through.op0_register()
                && before.op1_kind() == OpKind::Memory)
                .then_some(ordinal);
        }
    }
    None
}

/// The bytes from one place to the next bound of an object, hashed from
/// the end on, so that what is left of them from any place on is known.
struct Rest {
    bytes: Vec<u8>,
    /// What is hashed goes from here to the end.
    at: usize,
    /// `None` while all of it is zero.
    hash: Option<Hash>,
}

impl Rest {
    fn new(bytes: Vec<u8>) -> Self {
        Self {
            at: bytes.len(),
            bytes,
            hash: None,
        }
    }

    /// Whether the file has all of the `length` bytes asked for.
    fn is_in_file(&self, length: u64) -> bool {
        self.bytes.len() as u64 == length
    }

    /// What the bytes from `offset` on hold, less the zeros that end them;
    /// `None` where all are zero, as is what the file has no bytes for.
    /// `first` is the address of the first, and no later call has a higher
    /// `offset`. A slot for which `holds` is true has an address, which
    /// differs between builds and is not followed: `build`, which no other
    /// build shares, stands for it.
    fn from(
        &mut self,
        first: u64,
        offset: usize,
        holds: impl Fn(u64, &[u8]) -> bool,
        build: &str,
    ) -> Option<u64> {
        while self.at > offset {
            let slot = first.wrapping_add(self.at as u64).wrapping_sub(8);
            // One that starts before `offset` too: part of it lies behind.
            if slot.is_multiple_of(8)
                && self.at >= 8
                && holds(slot, &self.bytes[self.at - 8..self.at])
            {
                self.hash
                    .get_or_insert_with(|| Hash::new(b'z'))
                    .bytes(build.as_bytes());
            }
            self.at -= 1;
            let byte = self.bytes[self.at];
            if byte != 0 || self.hash.is_some() {
                self.hash.get_or_insert_with(|| Hash::new(b'z')).byte(byte);
            }
        }
        self.hash.map(Hash::finish)
    }
}

/// Whether the instruction loads the address `target` into a register.
fn holds_address(instruction: &iced_x86::Instruction, target: u64) -> bool {
    match instruction.mnemonic() {
        iced_x86::Mnemonic::Lea => {
            instruction.is_ip_rel_memory_operand() && instruction.ip_rel_memory_address() == target
        }
        iced_x86::Mnemonic::Mov => instruction
            .try_immediate(1)
            .is_ok_and(|held| held == target),
        _ => false,
    }
}

fn place_rows(
    image: &Image,
    index: &FunctionIndex,
    decoder: &mut FunctionDecoder<'_>,
    tables: &mut Tables,
    piece_references: &[u8],
    strings: &HashMap<u64, Option<u64>>,
    unproven_texts: &HashMap<u64, u64>,
) -> PlaceSections {
    let read_only = ReadOnly::new(image);
    let sections = image.section_ranges();
    // Objects of a known extent, and where the one that starts at an
    // address ends (the longest, where symbols of other sizes share it).
    let objects = image.data_objects(MAX_RELATIVE_RELOCATIONS);
    let object_end = |address: u64| {
        let at = objects.partition_point(|object| object.0 < address);
        objects[at..]
            .iter()
            .take_while(|object| object.0 == address)
            .map(|object| object.1)
            .max()
    };
    // The object of known extent `address` lies in. Symbols that overlap
    // name parts of one.
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (start, end) in &objects {
        match merged.last_mut() {
            Some(last) if *start < last.1 => last.1 = last.1.max(*end),
            _ => merged.push((*start, *end)),
        }
    }
    let object_around = |address: u64| {
        let at = merged.partition_point(|object| object.0 <= address);
        let object = merged[..at].last()?;
        (address < object.1).then_some(*object)
    };
    // The end of the section holding `address`; with no section headers,
    // the end of the read-only range. An address outside every section
    // (a symbol at the end of an empty array, the file header) holds
    // nothing.
    let section_end = |address: u64| {
        if sections.is_empty() {
            return read_only.end_of(address);
        }
        sections
            .iter()
            .filter(|range| range.0 <= address && address < range.1)
            .map(|range| range.1)
            .min()
            .or(Some(address))
    };
    let mut references = reference_rows(tables, piece_references);
    let starts = place_starts(image, index, &references, strings);
    // Where text that only data points to may end (see `whole_texts`).
    let text_ends = object_bounds(image, index);
    let object_starts = object_starts(image, index);
    // The end of the data segment holding `address`.
    let data_end = |address: u64| {
        if let Some(end) = read_only.in_code_end(address) {
            return Some(end);
        }
        image
            .info
            .segments
            .iter()
            .filter(|segment| {
                !segment.executable
                    && segment.address <= address
                    && address - segment.address < segment.memory_size
            })
            .map(|segment| segment.address.saturating_add(segment.memory_size))
            .max()
    };
    // Text in writable data is a place: it is keyed by where it lies and
    // what it starts with, never by its text alone.
    // A thread-local variable: its offset into the image's template.
    let tls = image.elf_tls(MAX_RELATIVE_RELOCATIONS);
    let tls_offset = |target: u64| {
        let tls = tls.as_ref()?;
        let offset = target.checked_sub(TLS_SPACE)?;
        (offset < tls.memory_size).then_some((offset, tls))
    };
    let is_place = |target: u64| {
        if tls_offset(target).is_some() {
            return true;
        }
        !(strings.get(&target).is_some_and(Option::is_some) && read_only.end_of(target).is_some())
            && (!image.is_executable_address(target) || read_only.in_code_end(target).is_some())
            && data_end(target).is_some()
    };
    // Jump tables, in the context of the function that jumps through them:
    // where each entry lands, and whether those are all the entries (the
    // ones a switch the analysis proves from its bytes admits, each landing
    // in the function or at the start of another, as a tail call does).
    // Entries read while they land in the function are not known to be all
    // of the table. An entry that lands at another function's start is
    // `OUTSIDE` among the landings, and that start is among the table's
    // pointers, which compare as any pointer to code does: by the pair of
    // the function there, whose own row shows its change (or, for a part
    // of this function, its owner's).
    //
    // What a switch says of a table holds for the code that switch bounds
    // and no other: a range check in one function bounds no other
    // function's reads of the same table (a constant array of function
    // pointers, which one function tail-calls through under a check, is a
    // switch's table to look at). So each is a view of the table (see
    // `Place::view`), numbered from one per address, and only the
    // references it holds for carry its number.
    let mut views: HashMap<u64, Vec<TableView>> = HashMap::new();
    let mut view_of = |table: u64, view: TableView| -> Option<u16> {
        let known = views.entry(table).or_default();
        let at = known.iter().position(|other| *other == view).or_else(|| {
            (known.len() < usize::from(MAX_SWITCH_VIEW)).then(|| {
                known.push(view);
                known.len() - 1
            })
        })?;
        u16::try_from(at + 1).ok()
    };
    // For a table with no proven extent, where a switch the analysis
    // recovers from the function's bytes (on whatever it assumes) lands
    // outside that function, other than at a function's start (see
    // `Features::table_landings`).
    let mut table_landings: Vec<(u64, u64)> = Vec::new();
    // Tables that lie in code (an x64 PE image's switch tables, indexed
    // from the image base after the function's code): read-only data up to
    // the end of the function that indexes them.
    let mut in_code: HashMap<u64, u64> = HashMap::new();
    // Where the indirect jumps of each function go that makes no other.
    let mut indirect_jumps: HashMap<u64, Vec<u64>> = HashMap::new();
    // Every place an indirect jump recovered in any function goes to.
    let mut landed: Vec<u64> = Vec::new();
    let image_base = (image.info.format == "pe" && image.info.architecture == "x86_64")
        .then(|| image.base_and_tls().0);
    for row in tables.functions.chunks_exact(FUNC_BYTES) {
        if u32_at(row, 52) & flag::INDIRECT_JUMP == 0 {
            continue;
        }
        let (start, count) = (u32_at(row, 24) as usize, u32_at(row, 28) as usize);
        let mut candidates: Vec<u64> = references
            .get(start..start + count)
            .unwrap_or_default()
            .iter()
            .filter(|reference| {
                holds_data(reference.kind)
                    && (is_place(reference.target) || image.is_executable_address(reference.target))
            })
            .map(|reference| reference.target)
            .collect();
        if candidates.is_empty() {
            continue;
        }
        candidates.sort_unstable();
        candidates.dedup();
        let (function_start, function_end) = (u64_at(row, 0), u64_at(row, 8));
        let decoded = decoder.decode(function_start, function_end);
        // The entries of each table a switch proven from its bytes reads,
        // by index: the whole table, as its range check admits. Each with
        // the address of the jump, and whether the source may hold the
        // table too.
        let mut proven_entries: HashMap<u64, Vec<ProvenSwitch>> = HashMap::new();
        // The jumps through each table of byte indices into a jump table,
        // with the end of what the jump's range check admits.
        let mut remaps: HashMap<u64, Vec<(u64, u64)>> = HashMap::new();
        // Where each table the analysis recovers sends control, whatever it
        // assumes: what a switch may run, not what it is proven to.
        let mut recovered: HashMap<u64, Vec<u64>> = HashMap::new();
        let mut known_jumps: Vec<u64> = Vec::new();
        if let Ok(graph) = crate::analysis::analyze_function(image, function_start, SWITCH_LIMITS) {
            let evidences = graph
                .blocks
                .iter()
                .flat_map(|block| &block.instructions)
                .filter_map(|instruction| {
                    Some((instruction.address, instruction.jump_table.as_ref()?))
                });
            for (jump, evidence) in evidences {
                recovered
                    .entry(evidence.table_address)
                    .or_default()
                    .extend(evidence.entries.iter().map(|entry| entry.target_address));
                if !evidence.assumes_beyond(false) {
                    known_jumps.push(jump);
                }
                if !evidence.assumptions.is_empty() {
                    continue;
                }
                proven_entries
                    .entry(evidence.table_address)
                    .or_default()
                    .push(ProvenSwitch {
                        jump,
                        entries: evidence
                            .entries
                            .iter()
                            .map(|entry| (entry.index, entry.target_address))
                            .collect(),
                        // Addresses, or offsets from a place of the
                        // source's choosing: an array a program may define
                        // (of functions, or of labels) and read elsewhere
                        // in the function, past what this switch admits. A
                        // compiler alone writes offsets from the table or
                        // the image base, whatever the image's format.
                        source: evidence.entries.iter().any(|entry| entry.bytes.len() > 8)
                            || evidence.target_base.is_some_and(|base| {
                                base != evidence.table_address && Some(base) != image_base
                            }),
                    });
                // Only MSVC writes a table of indices into a jump table;
                // elsewhere it is an array of the source's.
                if let Some(remap) = evidence
                    .index_remap
                    .as_ref()
                    .filter(|_| image_base.is_some())
                {
                    let end = remap.address.saturating_add(remap.bytes.len() as u64 / 2);
                    remaps.entry(remap.address).or_default().push((jump, end));
                }
            }
        }
        landed.extend(recovered.values().flatten());
        // Every indirect jump the function makes, recovered on no more than
        // what a call keeps: where they go is known.
        if decoded
            .instructions
            .iter()
            .filter(|instruction| instruction.flow == Flow::IndirectJump)
            .all(|instruction| known_jumps.contains(&instruction.address))
        {
            indirect_jumps.insert(
                function_start,
                recovered.values().flatten().copied().collect(),
            );
        }
        // Up to the next function the index gives: the function's code,
        // the parts of the same function its unwind rows chain right after
        // it, then any table it keeps after that code, inside its extent or
        // past its unwind data's end (decoding stops at such a table).
        let extent_end = index
            .at_entry(function_start)
            .map_or(function_end, |function| {
                let owner = image
                    .pe_x64_chained_owner(function.address)
                    .unwrap_or(function.address);
                let mut end = function.end.max(function_end);
                let mut ordinal = function.ordinal + 1;
                while ordinal < index.len() && ordinal - function.ordinal <= MAX_CHAINED_PARTS {
                    let next = index.function(ordinal);
                    if next.address < end || next.end <= next.address {
                        break;
                    }
                    if image.pe_x64_chained_owner(next.address) != Some(owner) {
                        return end.max(next.address);
                    }
                    end = next.end;
                    ordinal += 1;
                }
                end
            });
        for table in candidates {
            let based = decoded.based_tables.contains(&table);
            let lies_in_code = !is_place(table);
            // A table in code is one only the code indexes from the image
            // base, inside the function's own extent.
            if lies_in_code && !(based && function_start < table && table < extent_end) {
                continue;
            }
            let ordinal = |address: u64| {
                decoded
                    .instructions
                    .binary_search_by_key(&address, |instruction| instruction.address)
                    .ok()
                    .map(|at| at as u32)
            };
            let landing_of = |mut entries: Vec<(u32, u64)>| -> Option<TableView> {
                entries.sort_unstable();
                entries.dedup();
                let mut outside = Vec::new();
                let landing = entries
                    .iter()
                    .enumerate()
                    .map(|(at, (position, target))| {
                        if *position as usize != at {
                            return None;
                        }
                        ordinal(*target).or_else(|| {
                            index.at_entry(*target)?;
                            outside.push(*target);
                            Some(OUTSIDE)
                        })
                    })
                    .collect::<Option<Vec<u32>>>()
                    .filter(|landing| !landing.is_empty())?;
                Some(TableView::Jump {
                    landing,
                    outside,
                    all: true,
                })
            };
            // The function's references that index the table.
            let mut readers: Vec<usize> = (start..start + count)
                .filter(|at| {
                    let reference = &references[*at];
                    reference.target == table && reference.width == 0 && holds_data(reference.kind)
                })
                .collect();
            // The one instruction of the function that names the table, where
            // it reads it and always runs on to the jump.
            let only = match readers[..] {
                [only] => Some(references[only].instruction),
                _ => None,
            };
            // A read of a slot bound to a symbol of the image's own gives
            // the table another module may have in its place, which no
            // switch over the image's own bytes bounds: it has the view
            // every reference shares.
            readers.retain(|at| !references[*at].through);
            let only_load =
                |jump: u32| only.filter(|at| loads_before_jump(image, &decoded, *at, jump));
            let mut give =
                |readers: &mut Vec<usize>, view: TableView, holds_for: &dyn Fn(u32) -> bool| {
                    let bounds = !matches!(view, TableView::Jump { all: false, .. });
                    let Some(number) = view_of(table, view) else {
                        return;
                    };
                    readers.retain(|at| {
                        let reference = &mut references[*at];
                        if !holds_for(reference.instruction) {
                            return true;
                        }
                        reference.view = number;
                        // The range check bounds the index from zero up, so the
                        // code reads the table's entries and nothing before.
                        reference.indexed &= !bounds;
                        false
                    });
                };
            let switches = proven_entries.remove(&table).unwrap_or_default();
            // A table the source may hold: what a jump's range check admits
            // bounds that jump's own read alone, the jump through the table
            // itself or the load of the register it jumps to.
            for switch in switches.iter().filter(|switch| switch.source) {
                let Some(jump) = ordinal(switch.jump) else {
                    continue;
                };
                if let Some(view) = landing_of(switch.entries.clone()) {
                    let load = jump_load(image, &decoded, jump).or_else(|| only_load(jump));
                    give(&mut readers, view, &|at| at == jump || Some(at) == load);
                }
            }
            // A table only a compiler writes: its switch is all that reads it.
            let entries: Vec<(u32, u64)> = switches
                .iter()
                .filter(|switch| !switch.source)
                .flat_map(|switch| switch.entries.iter().copied())
                .collect();
            if let Some(view) = landing_of(entries) {
                give(&mut readers, view, &|_| true);
            } else if let Some(remaps) = remaps.get(&table) {
                if lies_in_code {
                    let end = remaps.iter().map(|(_, end)| *end).max().unwrap_or(table);
                    give(&mut readers, TableView::Bytes(end), &|_| true);
                } else {
                    // An array of bytes the source may hold, too.
                    for &(jump, end) in remaps {
                        let load = ordinal(jump).and_then(only_load);
                        give(&mut readers, TableView::Bytes(end), &|at| Some(at) == load);
                    }
                }
            }
            if !readers.is_empty() {
                table_landings.extend(
                    recovered
                        .get(&table)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|target| {
                            ordinal(*target).is_none() && index.at_entry(*target).is_none()
                        })
                        .map(|target| (function_start, target)),
                );
                if let Some(landing) = jump_table(
                    image,
                    table,
                    &decoded,
                    based.then_some(image_base).flatten(),
                ) {
                    let view = TableView::Jump {
                        landing,
                        outside: Vec::new(),
                        all: false,
                    };
                    give(&mut readers, view, &|_| true);
                }
            }
            if lies_in_code {
                in_code.insert(table, extent_end);
            }
        }
    }
    // An index the code bounds itself: what it reads starts at the target,
    // whatever object the source names, and stays inside what the place
    // there holds.
    if matches!(decoder.isa, Isa::X86 { bits: 64 })
        && let Some(hidden) = hidden_entries(image)
    {
        let unread = unread_handlers(image);
        // Every place code calls, jumps to or takes the address of, and
        // those no instruction names.
        let mut entered: Vec<u64> = references
            .iter()
            .map(|reference| reference.target)
            .filter(|target| image.is_executable_address(*target))
            .chain(hidden)
            .chain((0..index.len()).map(|ordinal| index.function(ordinal).address))
            .chain(landed)
            .collect();
        entered.sort_unstable();
        entered.dedup();
        // The functions with an indirect jump not known to stay in them,
        // and where they jump: such a jump may go to another part of the
        // same function, which one of them jumps to.
        let mut unknown: Vec<(u64, u64)> = Vec::new();
        let mut unknown_jumps: Vec<u64> = Vec::new();
        for row in tables.functions.as_chunks::<FUNC_BYTES>().0 {
            if u32_at(row, 52) & flag::INDIRECT_JUMP != 0
                && !indirect_jumps.contains_key(&u64_at(row, 0))
            {
                unknown.push((u64_at(row, 0), u64_at(row, 8)));
                let (start, count) = (u32_at(row, 24) as usize, u32_at(row, 28) as usize);
                unknown_jumps.extend(
                    references
                        .get(start..start + count)
                        .unwrap_or_default()
                        .iter()
                        .filter(|reference| reference.kind == RefKind::Jump)
                        .map(|reference| reference.target),
                );
            }
        }
        unknown.sort_unstable();
        unknown_jumps.sort_unstable();
        // How much of the place at an address its content covers.
        let covered = |target: u64| -> Option<u64> {
            if strings.get(&target).is_some_and(Option::is_some)
                && read_only.end_of(target).is_some()
            {
                return Some(string_at(image, target)?.len() as u64);
            }
            object_end(target)?.checked_sub(target)
        };
        for row in tables.functions.as_chunks::<FUNC_BYTES>().0 {
            let (start, count) = (u32_at(row, 24) as usize, u32_at(row, 28) as usize);
            let Some(rows) = references.get_mut(start..start + count) else {
                continue;
            };
            if !rows
                .iter()
                .any(|reference| reference.indexed && covered(reference.target).is_some())
            {
                continue;
            }
            let (function_start, function_end) = (u64_at(row, 0), u64_at(row, 8));
            // A PE image's language handlers keep the places they enter in
            // forms of their own, not read here.
            let next = unread.partition_point(|(_, end)| *end <= function_start);
            if unread
                .get(next)
                .is_some_and(|(start, _)| *start < function_end)
                || image.info.format == "pe" && !image.pe_x64_no_handler_covers(function_start)
            {
                continue;
            }
            let first = unknown_jumps.partition_point(|address| *address < function_start);
            if unknown_jumps
                .get(first)
                .is_some_and(|address| *address < function_end)
                || rows.iter().any(|reference| {
                    reference.kind == RefKind::Jump
                        && unknown[..unknown.partition_point(|part| part.0 <= reference.target)]
                            .last()
                            .is_some_and(|part| reference.target < part.1)
                })
            {
                continue;
            }
            // Where its own indirect jumps go, each known.
            let jumps = if u32_at(row, 52) & flag::INDIRECT_JUMP == 0 {
                &[][..]
            } else {
                match indirect_jumps.get(&function_start) {
                    Some(targets) => targets,
                    None => continue,
                }
            };
            let from = entered.partition_point(|address| *address <= function_start);
            let entries: Vec<u64> = entered[from..]
                .iter()
                .copied()
                .take_while(|address| *address < function_end)
                .chain(jumps.iter().copied())
                .collect();
            let bytes = mapped_bytes(image, function_start, function_end);
            if bytes.len() as u64 != function_end.saturating_sub(function_start) {
                continue;
            }
            let reach = super::index_bounds::reach(function_start, &bytes, &entries);
            if reach.is_empty() {
                continue;
            }
            let decoded = decoder.decode(function_start, function_end);
            for reference in rows.iter_mut().filter(|reference| reference.indexed) {
                let address = decoded
                    .instructions
                    .get(reference.instruction as usize)
                    .map(|instruction| instruction.address);
                if let Some(reach) = address.and_then(|address| reach.get(&address))
                    && covered(reference.target).is_some_and(|covered| *reach <= covered)
                {
                    reference.indexed = false;
                }
            }
        }
        // The address of writable data of no known extent, and what the
        // function accesses through it.
        let windows = image.info.format == "pe";
        for row in tables.functions.as_chunks::<FUNC_BYTES>().0 {
            let (start, count) = (u32_at(row, 24) as usize, u32_at(row, 28) as usize);
            let Some(rows) = references.get_mut(start..start + count) else {
                continue;
            };
            let is_wanted = |reference: &Reference| {
                reference.kind == RefKind::Data
                    && reference.access() == (0, 0)
                    && !(reference.indexed || reference.through)
                    && tls_offset(reference.target).is_none()
                    && read_only.end_of(reference.target).is_none()
                    && is_place(reference.target)
                    && object_end(reference.target).is_none()
            };
            if !rows.iter().any(is_wanted) {
                continue;
            }
            let (function_start, function_end) = (u64_at(row, 0), u64_at(row, 8));
            let next = unread.partition_point(|(_, end)| *end <= function_start);
            if unread
                .get(next)
                .is_some_and(|(start, _)| *start < function_end)
                || windows && !image.pe_x64_no_handler_covers(function_start)
            {
                continue;
            }
            let bytes = mapped_bytes(image, function_start, function_end);
            if bytes.len() as u64 != function_end.saturating_sub(function_start) {
                continue;
            }
            let code: Vec<iced_x86::Instruction> = iced_x86::Decoder::with_ip(
                64,
                &bytes,
                function_start,
                iced_x86::DecoderOptions::NONE,
            )
            .iter()
            .collect();
            let first = entered.partition_point(|address| *address <= function_start);
            let is_entered = entered
                .get(first)
                .is_some_and(|address| *address < function_end);
            for reference in rows.iter_mut().filter(|reference| is_wanted(reference)) {
                // The rows count the instructions in this order.
                let at = reference.instruction as usize;
                let reach = code.get(at).and_then(|taken| {
                    holds_address(taken, reference.target)
                        .then(|| super::address_reads::reach(&code, at, is_entered, windows))?
                });
                if let Some(reach) = reach
                    && let Some(view) = view_of(
                        reference.target,
                        TableView::Accessed(reference.target + reach),
                    )
                {
                    reference.view = view;
                }
            }
        }
    }
    let is_place = |target: u64| is_place(target) || in_code.contains_key(&target);
    let relative: Vec<(u64, u64)> = {
        let mut rows = image
            .elf_relative_relocations(MAX_RELATIVE_RELOCATIONS)
            .map(|(rows, _)| rows)
            .unwrap_or_default();
        rows.sort_unstable();
        rows
    };
    // A slot the loader binds to a symbol of this image (a global or a
    // table reached through the GOT, an exported table's entries) holds
    // that symbol's address: what it points to is part of what it holds.
    let bound = image.elf_defined_symbol_slots(MAX_RELATIVE_RELOCATIONS);
    // A slot the loader binds to a symbol by name, where that name alone
    // says what the slot holds (see `Image::elf_named_slots`): it holds
    // the name, whether this image defines the symbol or another module.
    let named = image.elf_named_slots(MAX_RELATIVE_RELOCATIONS);
    // An MSVC x64 RTTI complete object locator: 24 bytes, its signature 1,
    // its last field its own address relative to the image base, its type
    // descriptor and class descriptor addresses in the image, and the type
    // descriptor's name (16 bytes in) a decorated type name, `.?A`. A
    // place that starts at one ends with it; without every check a place
    // ends as any other.
    let pe_base = (image.info.format == "pe" && image.info.architecture == "x86_64")
        .then(|| image.base_and_tls().0);
    let locator_end = |target: u64| locator_end(image, pe_base?, target);
    // An MSVC x64 throw information record (what `_CxxThrowException`
    // takes): its attributes, then the image-relative addresses of the
    // destructor to run, of a forward-compatibility handler and of the
    // array of the types a handler may catch it as, each type with its
    // properties, a type descriptor whose decorated name starts with `.`,
    // its member displacements, its size and its copy constructor. What it
    // holds is read through those addresses: the bytes of each part and
    // its type names, and the functions it names, which compare as any
    // pointer to code does. None unless every part is where it says and
    // checks out.
    let throw_info = |target: u64| -> Option<(Vec<u8>, Vec<u64>)> {
        let base = pe_base?;
        let words = |at: u64, count: u64| -> Option<Vec<u32>> {
            let bytes = mapped_bytes(image, at, at.checked_add(count * 4)?);
            (bytes.len() as u64 == count * 4).then(|| {
                bytes
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|word| u32::from_le_bytes(*word))
                    .collect()
            })
        };
        let mut material = Vec::new();
        let mut functions = Vec::new();
        let mut code = |rva: u32, material: &mut Vec<u8>| -> Option<()> {
            if rva == 0 {
                material.push(0);
                return Some(());
            }
            let address = base.checked_add(u64::from(rva))?;
            if !image.is_executable_address(address) {
                return None;
            }
            material.push(b'*');
            functions.push(address);
            Some(())
        };
        let info = words(target, 4)?;
        if info[0] >= 0x20 || info[3] == 0 {
            return None;
        }
        material.extend_from_slice(&info[0].to_le_bytes());
        code(info[1], &mut material)?;
        code(info[2], &mut material)?;
        let array = base.checked_add(u64::from(info[3]))?;
        let count = *words(array, 1)?.first()?;
        if !(1..=64).contains(&count) {
            return None;
        }
        material.extend_from_slice(&count.to_le_bytes());
        for rva in words(array + 4, u64::from(count))? {
            let caught = words(base.checked_add(u64::from(rva))?, 7)?;
            if caught[0] >= 0x20 || caught[1] == 0 {
                return None;
            }
            let descriptor = base.checked_add(u64::from(caught[1]))?;
            let name = mapped_bytes(image, descriptor + 16, descriptor + 16 + 512);
            let end = name.iter().position(|byte| *byte == 0)?;
            if end < 2 || name[0] != b'.' {
                return None;
            }
            material.extend_from_slice(&caught[0].to_le_bytes());
            material.extend_from_slice(&name[..=end]);
            for field in &caught[2..6] {
                material.extend_from_slice(&field.to_le_bytes());
            }
            code(caught[6], &mut material)?;
        }
        Some((material, functions))
    };
    // A pointer the loader sets to an indirect function names that function,
    // not its resolver.
    let indirect: HashMap<u64, u64> = indirect_slots(image).into_iter().collect();
    let pointer_at = |slot: u64, word: &[u8]| -> Option<u64> {
        if indirect.contains_key(&slot) {
            return Some(indirect_target(slot));
        }
        if let Some(target) = bound.get(&slot) {
            return Some(*target);
        }
        if let Ok(at) = relative.binary_search_by_key(&slot, |row| row.0) {
            return Some(relative[at].1);
        }
        let value = u64::from_le_bytes(word.try_into().ok()?);
        let layout = &decoder.layout;
        (layout.address_in_field(value, Some(slot)) || layout.ends_image_and_copy(value))
            .then_some(value)
    };
    // The object a pointer of the source leads into, whatever its address
    // alone may be. Of the addresses at which an object ends nothing says
    // which of the two the pointer belongs to.
    let ends: std::collections::HashSet<u64> = objects.iter().map(|object| object.1).collect();
    let unbounded = |target: u64| {
        !is_thread_local(target)
            && read_only.end_of(target).is_some()
            && !image.is_executable_address(target)
            && !strings.get(&target).is_some_and(Option::is_some)
            && object_end(target).is_none()
            && !ends.contains(&target)
    };
    let relro = image.elf_relro_range();
    // By the bounds next to it on both sides, what lies between them: where
    // the first byte that is not zero is, and a hash from there on up to the
    // last. `None` where that is too much, or may hold an address, of which
    // the bytes say nothing.
    let gaps: std::cell::RefCell<HashMap<(u64, u64), Held>> = Default::default();
    // What the image holds around the text at `address`, for any object the
    // text may be in: nothing says that one starts there, as the bytes of a
    // number before it may read as the NUL of another text. So everything
    // from the last bound before the address to the next behind it counts.
    // The zeros at either end a linker may have put there: whoever reads
    // them, or not, reads the same in both builds.
    let surrounded = |address: u64| -> Option<u64> {
        // The first of its section starts there, unless the address is where
        // the section before it ends.
        let is_first = sections.iter().any(|range| range.0 == address)
            && sections.iter().all(|range| range.1 != address);
        let first = if is_first {
            address
        } else {
            if mapped_bytes(image, address.checked_sub(1)?, address) != [0] {
                return None;
            }
            *text_ends[..text_ends.partition_point(|bound| *bound < address)].last()?
        };
        let next = next_after(&text_ends, address).unwrap_or(u64::MAX);
        let end = next
            .min(section_end(address)?)
            .min(read_only.end_of(address)?);
        if section_end(first) != section_end(address) || read_only.end_of(first)? < end {
            return None;
        }
        let read = || {
            let length = end.checked_sub(first).filter(|it| *it <= MAX_GAP_BYTES)?;
            let bytes = mapped_bytes(image, first, end);
            let holds_address = (first & !7..end)
                .step_by(8)
                .any(|slot| named.contains_key(&slot))
                || may_hold_address(image, &decoder.layout, relro.as_ref(), first, length);
            if bytes.len() as u64 != length || holds_address {
                return None;
            }
            let from = bytes.iter().position(|byte| *byte != 0)?;
            let to = bytes.iter().rposition(|byte| *byte != 0)? + 1;
            let mut hash = Hash::new(b'g');
            hash.bytes(&bytes[from..to]);
            Some((first + from as u64, hash.finish()))
        };
        let (from, bytes) = (*gaps.borrow_mut().entry((first, end)).or_insert_with(read))?;
        let mut hash = Hash::new(b'G');
        hash.u64(bytes);
        hash.u64(address.checked_sub(from)?);
        Some(hash.finish().max(1))
    };
    // The groups of virtual tables.
    let groups = {
        let extents = image.elf_vtable_extents(MAX_RELATIVE_RELOCATIONS);
        let mut groups: Vec<(u64, u64)> = extents
            .map(|(rows, _)| rows)
            .unwrap_or_default()
            .iter()
            .map(|(start, size, _)| (*start, start.saturating_add(*size)))
            .collect();
        groups.sort_unstable();
        groups
    };
    // The group asked about last, and its bytes: a file is slow to read word
    // by word.
    let read: std::cell::RefCell<((u64, u64), Vec<u8>)> = Default::default();
    // Whether `target` is where a table of its group starts: behind an offset
    // to the top and the type information, which no slot for a function is,
    // or behind the two zeros of a group without any.
    let is_address_point = |target: u64| -> bool {
        let Some(group) = groups[..groups.partition_point(|group| group.0 < target)].last() else {
            return false;
        };
        if target >= group.1 || !target.is_multiple_of(8) || target - group.0 < 16 {
            return false;
        }
        let mut read = read.borrow_mut();
        if read.0 != *group {
            *read = (*group, mapped_bytes(image, group.0, group.1));
        }
        let word = |slot: u64| {
            let at = (slot - group.0) as usize;
            let bytes: [u8; 8] = read.1.get(at..at + 8)?.try_into().ok()?;
            let symbol = named.get(&slot);
            Some((
                u64::from_le_bytes(bytes),
                pointer_at(slot, &bytes),
                symbol.map(|symbol| symbol.name.starts_with("_ZTI")),
            ))
        };
        let (Some((top, None, None)), Some(info)) = (word(target - 16), word(target - 8)) else {
            return false;
        };
        (-(1 << 24)..=0).contains(&(top as i64))
            && match info {
                (_, _, Some(is_type)) => is_type,
                (_, Some(info), None) => !image.is_executable_address(info),
                (value, None, None) => value == 0 && top == 0 && target == group.0 + 16,
            }
    };
    // How a pointer of the source compares at `target`, whose address alone
    // says too little. An address strictly inside any other object may be one
    // the source counts from, less an offset, and stays unproven.
    let source_view = |target: u64| match object_around(target) {
        Some(_) => is_address_point(target).then_some(INSIDE),
        None => (surrounded(target).is_some() || short_string_at(image, target).is_some())
            .then_some(FOLLOWED),
    };
    let functions: std::collections::HashSet<u64> = (0..index.name_count())
        .map(|ordinal| index.name(ordinal))
        .filter(|name| {
            name.kind == crate::function_index::NameKind::Function
                && name.inferred_from.is_none()
                && !name.name.contains(".cold")
        })
        .map(|name| name.address)
        .collect();
    let is_function = |target: u64| functions.contains(&target);
    let classes = super::class_tables::ClassTables::new(
        super::class_tables::Source {
            image,
            index,
            named: &named,
            pointer: &pointer_at,
            is_address_point: &is_address_point,
            is_function: &is_function,
        },
        &groups,
    );
    let mut source_views: HashMap<u64, Option<u16>> = HashMap::new();
    if matches!(decoder.isa, Isa::X86 { bits: 64 }) {
        for row in tables.functions.as_chunks::<FUNC_BYTES>().0 {
            let (start, count) = (u32_at(row, 24) as usize, u32_at(row, 28) as usize);
            let Some(rows) = references.get_mut(start..start + count) else {
                continue;
            };
            let mut wanted: Vec<usize> = (0..rows.len())
                .filter(|at| {
                    let reference = &rows[*at];
                    reference.kind == RefKind::Data
                        && reference.access() == (0, 0)
                        && !(reference.indexed || reference.through)
                        && source_views
                            .entry(reference.target)
                            .or_insert_with(|| {
                                let target = reference.target;
                                unbounded(target).then(|| source_view(target)).flatten()
                            })
                            .is_some()
                })
                .collect();
            if wanted.is_empty() {
                continue;
            }
            let (function_start, function_end) = (u64_at(row, 0), u64_at(row, 8));
            let is_inside = |at: usize| source_views[&rows[at].target] == Some(INSIDE);
            if !classes.is_special(function_start) {
                wanted.retain(|at| !is_inside(*at));
                if wanted.is_empty() {
                    continue;
                }
            }
            let bytes = mapped_bytes(image, function_start, function_end);
            if bytes.len() as u64 != function_end.saturating_sub(function_start) {
                continue;
            }
            let windows = image.info.format == "pe";
            let Some(code) =
                super::source_pointers::Code::new(function_start, &bytes, windows, &is_function)
            else {
                continue;
            };
            let mut of_the_source = Vec::new();
            // By target, and those of one in the order of the code.
            wanted.sort_by_key(|at| rows[*at].target);
            let is_wanted = |target: u64| {
                wanted
                    .binary_search_by_key(&target, |at| rows[*at].target)
                    .is_ok()
            };
            let takes = code.takes(is_wanted);
            let of_tables: Vec<(u64, usize)> = takes
                .iter()
                .filter(|take| source_views[&take.0] == Some(INSIDE))
                .copied()
                .collect();
            let set = classes.proven(function_start, &code, &of_tables);
            // The other references of the function to these.
            let mut others: Vec<u64> = rows
                .iter()
                .filter(|reference| {
                    reference.kind != RefKind::Data
                        || reference.access() != (0, 0)
                        || reference.indexed
                        || reference.through
                })
                .map(|reference| reference.target)
                .filter(|target| is_wanted(*target))
                .collect();
            others.sort_unstable();
            for same in wanted.chunk_by(|left, right| rows[*left].target == rows[*right].target) {
                let target = rows[same[0]].target;
                let first = takes.partition_point(|take| take.0 < target);
                let takes = takes[first..].iter().take_while(|take| take.0 == target);
                if takes.clone().count() == same.len() && others.binary_search(&target).is_err() {
                    let proven = same.iter().zip(takes);
                    of_the_source.extend(
                        proven
                            .filter(|(at, take)| match is_inside(**at) {
                                true => set.binary_search(&take.1).is_ok(),
                                false => code.is_of_the_source(take.1),
                            })
                            .map(|(at, _)| *at),
                    );
                }
            }
            for at in of_the_source {
                rows[at].view = source_views[&rows[at].target].unwrap_or(0);
            }
        }
    }
    // The views join the stored rows; the pieces' references, in no
    // function's extent, have none.
    for (row, reference) in tables
        .references
        .as_chunks_mut::<REF_BYTES>()
        .0
        .iter_mut()
        .zip(&references)
    {
        row[12..].copy_from_slice(&reference.packed().to_le_bytes());
    }
    // MSVC x64 RTTI, read by what it says rather than where it lies, so
    // that it compares the same when the data around it moves. Only an
    // image that lists its base relocations says which words hold
    // addresses; without them nothing here is recognized.
    let relocations_listed = pe_base.is_some() && decoder.layout.relocated.is_some();
    let type_name = |descriptor: u64| type_name(image, descriptor);
    let locator_material = |target: u64| locator_material(image, pe_base?, target);
    // A virtual table: the slot before it holds the address of a complete
    // object locator, and its slots, each patched by a base relocation,
    // point into code up to the first that does not (the next table's
    // locator slot) or up to the next place: a linker may lay other data
    // right after the table, such as a table of function pointers, which
    // is a place of its own. The locator and every slot are what it holds.
    let virtual_table = |target: u64| -> Option<(u64, Vec<u64>)> {
        if !relocations_listed || !target.is_multiple_of(8) {
            return None;
        }
        let word = |slot: u64| -> Option<u64> {
            let bytes = mapped_bytes(image, slot, slot.checked_add(8)?);
            (bytes.len() == 8)
                .then(|| pointer_at(slot, &bytes))
                .flatten()
        };
        let locator = word(target.checked_sub(8)?)?;
        locator_material(locator)?;
        let next = starts
            .get(starts.partition_point(|start| *start <= target))
            .copied()
            .unwrap_or(u64::MAX);
        let end = section_end(target)?.min(next);
        let mut functions = Vec::new();
        for at in (target..end.saturating_sub(7))
            .step_by(8)
            .take(MAX_VTABLE_SLOTS)
        {
            match word(at) {
                Some(function) if image.is_executable_address(function) => functions.push(function),
                _ => break,
            }
        }
        (!functions.is_empty()).then_some((locator, functions))
    };
    // A type descriptor: the address of type_info's virtual table (one as
    // above), a word the runtime fills (zero in the image), then the
    // decorated name. Its extent ends with the name.
    let type_descriptor = |target: u64| -> Option<(u64, Vec<u8>)> {
        if !relocations_listed || !target.is_multiple_of(8) {
            return None;
        }
        let name = type_name(target)?;
        let bytes = mapped_bytes(image, target, target.checked_add(16)?);
        if bytes.len() != 16 || bytes[8..].iter().any(|byte| *byte != 0) {
            return None;
        }
        let table = pointer_at(target, &bytes[..8])?;
        virtual_table(table)?;
        Some((table, name))
    };
    let mut pointers: Vec<u8> = Vec::new();
    let mut rows: Vec<((u64, u8, u16), Vec<u8>)> = Vec::new();
    // The lists already stored, by the end of the data (see `share_list`).
    let mut stored: HashMap<u64, Range<usize>> = HashMap::new();
    // What the pointers stored in places point to.
    let mut pointees: Vec<u64> = Vec::new();
    // What of the C++ runtime's the image names, by address.
    let mut runtime = RuntimeRows::new(image, index);
    // The bytes read of places only data points to.
    let bytes_read = std::cell::Cell::new(0u64);
    // Text of 1 to 3 characters a pointer of the source leads to, where the
    // image names its tables: no number of one lies apart from them.
    let short_text = |target: u64, view: u16| {
        if view != FOLLOWED || objects.is_empty() {
            return None;
        }
        let text = short_string_at(image, target)?;
        let length = text.len() as u64 + 1;
        (!may_hold_address(image, &decoder.layout, relro.as_ref(), target, length))
            .then(|| (text_key(&text), false))
    };
    // One place: its bytes up to the next place, or the access width,
    // with each pointer left out and recorded. An address taken or indexed
    // at the start of an object of known extent: that whole object, past
    // any place inside it. A place only data points to that holds a string
    // is that string.
    // What data more than one pointer away holds past a proven extent proves
    // nothing (see `KeyContext::pointed`), and is not read (`far`).
    let far = std::cell::Cell::new(false);
    let mut place =
        |(target, width, view): (u64, u8, u16), pointed: bool, pointees: &mut Vec<u64>| {
            let thread_local = tls_offset(target);
            let code_table_end = in_code.get(&target).copied();
            let writable = thread_local.is_some()
                || (read_only.end_of(target).is_none() && code_table_end.is_none());
            let list_start = pointers.len();
            // Where in the list of its pointers the next one goes.
            let listed = |pointers: &[u8]| ((pointers.len() - list_start) / 8) as u32;
            // Where the bytes read as plain data end.
            let mut run_end = None;
            let mut hash = Hash::new(b'P');
            // The same but for how the runtime's names are bound, once a slot
            // holds one.
            let mut unbound: Option<Hash> = None;
            let mut runtime_slots = Vec::new();
            // What a switch says of the table bounds one a running program may
            // write no more than the image does.
            let table = view
                .checked_sub(1)
                .filter(|_| width == 0)
                .and_then(|at| views.get(&target)?.get(usize::from(at)))
                .filter(|table| !writable || matches!(table, TableView::Accessed(_)));
            // How far the function accesses writable data. The place compares
            // by what it holds up to the next, as for every other reader (the
            // other build may not show how far the function goes).
            let accessed = match table {
                Some(TableView::Accessed(end)) => Some(*end),
                _ => None,
            };
            let (jump, proven) = match table {
                Some(TableView::Jump {
                    landing,
                    outside,
                    all,
                }) => (Some((landing, outside, all)), None),
                Some(TableView::Bytes(end)) => (None, Some(*end)),
                Some(TableView::Accessed(_)) | None => (None, None),
            };
            // Text: data points to it, or code takes it and it is not whole
            // (see `whole_texts`). Read-only text is keyed by its text alone,
            // as a string is, whole or not (see `Place::text`).
            let text = (pointed && view != ENTIRE && thread_local.is_none())
                .then(|| string_at(image, target))
                .flatten()
                .map(|text| {
                    let whole = (writable || object_starts.contains(&target))
                        && text_tail(
                            image,
                            &decoder.layout,
                            next_after(&text_ends, target),
                            target,
                            &text,
                        )
                        .is_some();
                    (text_key(&text), whole)
                })
                .or_else(|| {
                    (!pointed && width == 0 && view != INSIDE)
                        .then(|| unproven_texts.get(&target).map(|key| (*key, false)))
                        .flatten()
                })
                .or_else(|| short_text(target, view))
                .filter(|(_, whole)| *whole || !writable);
            let mut content = None;
            let mut whole = true;
            let mut sized = false;
            let mut open = 0u64;
            let mut is_text = false;
            if let Some((offset, tls)) = thread_local {
                // Each thread's copy starts as the template: its initial bytes
                // (`.tdata`), then zeros (`.tbss`), up to the next place.
                let next = starts
                    .get(starts.partition_point(|start| *start <= target))
                    .copied()
                    .unwrap_or(u64::MAX)
                    .min(TLS_SPACE + tls.memory_size)
                    .min(if width != 0 {
                        target.saturating_add(u64::from(width))
                    } else {
                        u64::MAX
                    });
                let end = (next - TLS_SPACE).min(offset + MAX_TLS_PLACE_BYTES);
                let initial = end.min(tls.file_size);
                let mut bytes = if offset < initial {
                    mapped_bytes(image, tls.address + offset, tls.address + initial)
                } else {
                    Vec::new()
                };
                bytes.resize((end - offset) as usize, 0);
                hash.byte(b'T');
                hash.u32(bytes.len() as u32);
                // Where the variable ends is not known (a width says what is
                // read).
                if width == 0 && end < tls.file_size {
                    whole = false;
                    open = end - offset;
                }
                let mut at = 0;
                while at < bytes.len() {
                    let slot = tls.address + offset + at as u64;
                    if slot.is_multiple_of(8)
                        && at + 8 <= bytes.len()
                        && slot < tls.address + tls.file_size
                    {
                        if let Some(symbol) = named.get(&slot).filter(|symbol| !symbol.defined) {
                            symbol_in(&mut hash, at, symbol);
                            at += 8;
                            continue;
                        }
                        if let Some(pointee) = pointer_at(slot, &bytes[at..at + 8]) {
                            hash.byte(b'*');
                            hash.u32(at as u32);
                            pointers.extend_from_slice(&pointee.to_le_bytes());
                            pointees.push(pointee);
                            at += 8;
                            continue;
                        }
                    }
                    hash.byte(bytes[at]);
                    at += 1;
                }
            } else if let Some((landing, outside, all)) = jump {
                hash.byte(b'J');
                for ordinal in landing {
                    hash.u32(*ordinal);
                }
                for start in outside {
                    pointers.extend_from_slice(&start.to_le_bytes());
                    pointees.push(*start);
                }
                whole = *all;
            } else if let Some((locator, functions)) =
                (width == 0 && !writable && thread_local.is_none())
                    .then(|| virtual_table(target))
                    .flatten()
            {
                hash.byte(b'V');
                hash.u32(functions.len() as u32);
                for pointee in std::iter::once(locator).chain(functions) {
                    pointers.extend_from_slice(&pointee.to_le_bytes());
                    pointees.push(pointee);
                }
            } else if let Some(material) = (width == 0 && !writable && thread_local.is_none())
                .then(|| locator_material(target))
                .flatten()
            {
                hash.byte(b'L');
                hash.u32(material.len() as u32);
                hash.bytes(&material);
            } else if let Some((table, name)) = (width == 0 && thread_local.is_none())
                .then(|| type_descriptor(target))
                .flatten()
            {
                hash.byte(b'D');
                hash.bytes(&name);
                pointers.extend_from_slice(&table.to_le_bytes());
                pointees.push(table);
            } else if let Some((key, text_whole)) = text {
                is_text = true;
                whole = text_whole;
                if writable {
                    hash.byte(b'S');
                    hash.u64(key);
                } else {
                    content = Some(key);
                }
            } else if let Some((origin, end)) =
                (view == INSIDE).then(|| object_around(target)).flatten()
            {
                // The object once, however many pointers lead into it.
                let entire = writable
                    || object_end(origin) != Some(end)
                    || strings.get(&origin).is_some_and(Option::is_some)
                    || unproven_texts.contains_key(&origin)
                    || string_at(image, origin).is_some();
                let pointee = if entire {
                    entire_target(origin)
                } else {
                    origin
                };
                hash.byte(b'+');
                hash.u64(target - origin);
                pointers.extend_from_slice(&pointee.to_le_bytes());
                pointees.push(pointee);
                sized = true;
            } else if let Some((material, functions)) =
                (!writable).then(|| throw_info(target)).flatten()
            {
                hash.byte(b'X');
                hash.u32(material.len() as u32);
                hash.bytes(&material);
                for function in functions {
                    pointers.extend_from_slice(&function.to_le_bytes());
                    pointees.push(function);
                }
            } else {
                // A table a proven switch reads ends where its range check
                // says; otherwise a data symbol's size, taken as the object's
                // extent on the stated assumption (see `Place::sized`).
                let object = match view {
                    ENTIRE => object_around(target).map(|object| object.1),
                    _ => (width == 0)
                        .then(|| proven.or_else(|| object_end(target)))
                        .flatten(),
                };
                // An instruction that reads a width reads all of it, whatever
                // other code reads part of it.
                let next = if width != 0 && !writable {
                    u64::MAX
                } else {
                    object.unwrap_or_else(|| {
                        starts
                            .get(starts.partition_point(|start| *start <= target))
                            .copied()
                            .unwrap_or(u64::MAX)
                    })
                };
                let end = read_only
                    .end_of(target)
                    .or_else(|| data_end(target))
                    .or(code_table_end)
                    .unwrap_or(target)
                    .min(section_end(target).unwrap_or(target))
                    .min(next)
                    .min(if width != 0 {
                        target.saturating_add(u64::from(width))
                    } else {
                        u64::MAX
                    });
                let (end, whole_end, by_symbol) = match (writable, locator_end(target)) {
                    (false, Some(locator)) => (end.min(locator), Some(locator), false),
                    _ => match width {
                        0 => (end, object, proven.is_none()),
                        width => (end, Some(target.saturating_add(u64::from(width))), false),
                    },
                };
                whole = whole_end == Some(end);
                sized = whole && by_symbol;
                let mut bytes = if far.get() && !writable && !whole {
                    Vec::new()
                } else {
                    mapped_bytes(image, target, end)
                };
                if pointed {
                    bytes_read.set(bytes_read.get() + bytes.len() as u64);
                }
                // A writable place holds what the loader puts there: the
                // file's bytes, then zeros up to its extent. The zeros that end
                // it are left out, so zeros the file holds and zeros the loader
                // fills hash alike. The extent of an object of known size is
                // its length; an extent that only runs to the next place is no
                // length of the object's (the gap before a neighbour aligned
                // apart counts in it), and is kept beside the content as
                // `open`, which the two builds' keys check apart.
                let mut length = bytes.len() as u64;
                if writable {
                    let extent = end.saturating_sub(target);
                    let held = initial_bytes_end(target, &bytes, |slot, word| {
                        named.contains_key(&slot) || pointer_at(slot, word).is_some()
                    });
                    bytes.truncate(held);
                    if whole {
                        length = length.max(extent);
                    } else {
                        length = u64::MAX;
                        whole = accessed.is_some_and(|accessed| accessed <= end);
                        open = if whole { 0 } else { extent };
                    }
                }
                hash.u64(length);
                run_end = Some(end);
                let mut at = 0;
                while at < bytes.len() {
                    let slot = target + at as u64;
                    if slot.is_multiple_of(8)
                        && at + 8 <= bytes.len()
                        && let Some(symbol) = named.get(&slot)
                    {
                        // A symbol this image defines: the name, and what the
                        // object holds, as for any pointer; without the pointer
                        // the slot is read as any other.
                        let pointee = symbol
                            .defined
                            .then(|| pointer_at(slot, &bytes[at..at + 8]))
                            .flatten();
                        if !symbol.defined || pointee.is_some() {
                            let pointer = pointee.map(|_| listed(&pointers));
                            if let Some(row) = runtime.by_symbol(symbol, pointer) {
                                let unbound = unbound.get_or_insert(hash);
                                unbound.byte(b'r');
                                unbound.u32(at as u32);
                                unbound.bytes(symbol.name.as_bytes());
                                unbound.byte(0);
                                unbound.u64(symbol.addend as u64);
                                runtime_slots.push(row);
                            } else if let Some(unbound) = &mut unbound {
                                symbol_in(unbound, at, symbol);
                            }
                            symbol_in(&mut hash, at, symbol);
                            if let Some(pointee) = pointee {
                                pointers.extend_from_slice(&pointee.to_le_bytes());
                                pointees.push(pointee);
                            }
                            at += 8;
                            continue;
                        }
                    }
                    if slot % 8 == 0
                        && at + 8 <= bytes.len()
                        && let Some(pointee) = pointer_at(slot, &bytes[at..at + 8])
                    {
                        let around = object_around(pointee).map(|object| object.0);
                        let held = runtime.by_address(pointee, around, listed(&pointers));
                        if let Some((row, name, addend)) = held {
                            let unbound = unbound.get_or_insert(hash);
                            unbound.byte(b'r');
                            unbound.u32(at as u32);
                            unbound.bytes(name.as_bytes());
                            unbound.byte(0);
                            unbound.u64(addend);
                            runtime_slots.push(row);
                        } else if let Some(unbound) = &mut unbound {
                            unbound.byte(b'*');
                            unbound.u32(at as u32);
                        }
                        hash.byte(b'*');
                        hash.u32(at as u32);
                        pointers.extend_from_slice(&pointee.to_le_bytes());
                        pointees.push(pointee);
                        at += 8;
                        continue;
                    }
                    hash.byte(bytes[at]);
                    if let Some(unbound) = &mut unbound {
                        unbound.byte(bytes[at]);
                    }
                    at += 1;
                }
            }
            if let Some(unbound) = unbound {
                runtime.places.push(RuntimePlace {
                    at: (target, width, view),
                    content: unbound.finish(),
                    slots: runtime_slots,
                });
            }
            let mut row = Vec::with_capacity(PLACE_BYTES);
            row.extend_from_slice(&target.to_le_bytes());
            row.extend_from_slice(&content.unwrap_or_else(|| hash.finish()).to_le_bytes());
            let list = share_list(&mut pointers, list_start, run_end, &mut stored);
            row.extend_from_slice(&((list.start / 8) as u32).to_le_bytes());
            row.extend_from_slice(&((list.len() / 8) as u32).to_le_bytes());
            let flags = u32::from(jump.is_some())
                | u32::from(writable) << 1
                | u32::from(whole) << 2
                | u32::from(sized) << 3
                | u32::from(is_text) << 4
                | u32::from(is_text && string_at(image, target).is_none()) << 5;
            row.extend_from_slice(&flags.to_le_bytes());
            row.extend_from_slice(&(u32::from(width) | u32::from(view) << 16).to_le_bytes());
            row.extend_from_slice(&open.to_le_bytes());
            let object = object_around(target).map_or(target, |object| object.0);
            row.extend_from_slice(&object.to_le_bytes());
            row
        };
    // One place per address and access width: an instruction that reads
    // a known width at exactly the target compares those bytes (a
    // constant); one that takes or indexes the address compares up to the
    // next place, or as its function's switch reads it.
    let mut targets: Vec<(u64, u8, u16)> = references
        .iter()
        .filter(|reference| holds_data(reference.kind) && is_place(reference.target))
        .map(|reference| (reference.target, reference.width, reference.view))
        .collect();
    targets.sort_unstable();
    targets.dedup();
    for key in &targets {
        rows.push((*key, place(*key, false, &mut pointees)));
    }
    // The data those places point to, so a pointer compares by what it
    // points to, and that by what it points to, to the end.
    let limits = Limits::get();
    let mut pointed = std::collections::HashSet::new();
    let mut cut = false;
    // The objects the pointers of the objects code names lead into.
    let mut near_objects = std::collections::HashSet::new();
    while !pointees.is_empty() && !cut {
        pointees.sort_unstable();
        pointees.dedup();
        for pointee in std::mem::take(&mut pointees) {
            // As every reader shares it: no function's switch bounds what is
            // read through a pointer.
            let key = if let Some(origin) = entire_object(pointee) {
                (origin, 0, ENTIRE)
            } else if !is_place(pointee) {
                continue;
            } else if object_end(pointee).is_none()
                && object_around(pointee).is_some_and(|object| object.0 >> 48 == 0)
            {
                (pointee, 0, INSIDE)
            } else if unbounded(pointee) && object_around(pointee).is_none() {
                (pointee, 0, FOLLOWED)
            } else {
                (pointee, 0, 0)
            };
            if targets.binary_search(&key).is_ok() || pointed.contains(&key) {
                continue;
            }
            // What the pointers of the objects code names lead to, and the
            // whole of the object where one points into it, is read whatever
            // the limits: no difference in it may go unsaid.
            if !far.get() && key.2 == INSIDE {
                near_objects.extend(object_around(pointee).map(|object| object.0));
            }
            let near = !far.get() || near_objects.contains(&key.0);
            let limit =
                pointed.len() >= limits.pointed_places || bytes_read.get() >= limits.pointed_bytes;
            if limit && !near {
                cut = true;
                continue;
            }
            pointed.insert(key);
            rows.push((key, place(key, true, &mut pointees)));
        }
        far.set(true);
    }
    rows.sort_unstable_by_key(|row| row.0);
    // What lies around the texts that nothing of their own bounds (see
    // `FOLLOWED`).
    for ((address, _, view), row) in &mut rows {
        let flags = u32_at(row, 24);
        if *view == FOLLOWED
            && flags & 1 << 4 != 0
            && flags & 1 << 2 == 0
            && let Some(open) = surrounded(*address)
        {
            row[32..40].copy_from_slice(&open.to_le_bytes());
        }
    }
    // What lies past writable data of no known extent, up to the next bound
    // of an object (see `Place::open`): the object may go on there.
    let mut ends: Vec<(u64, usize)> = rows
        .iter()
        .enumerate()
        .filter(|(_, (_, row))| u32_at(row, 24) & 2 != 0 && u64_at(row, 32) != 0)
        .map(|(at, ((address, ..), row))| (address.saturating_add(u64_at(row, 32)), at))
        .collect();
    ends.sort_unstable();
    let mut ends = &ends[..];
    while let Some((end, at)) = ends.first().copied() {
        let (space, limit) = match (rows[at].0.0 >= TLS_SPACE, &tls) {
            (true, Some(tls)) => (
                tls.address.wrapping_sub(TLS_SPACE),
                TLS_SPACE + tls.file_size,
            ),
            _ => (0, section_end(end - 1).unwrap_or(end)),
        };
        let bound = next_after(&text_ends, end - 1).map_or(limit, |next| next.min(limit));
        let run = ends.partition_point(|(end, _)| *end <= bound).max(1);
        let (run, others) = ends.split_at(run);
        ends = others;
        // From the start of a slot: the place may end inside one.
        let first = end.wrapping_add(space) & !7;
        let mut rest = Rest::new(mapped_bytes(image, first, bound.wrapping_add(space)));
        for (next, at) in run.iter().rev() {
            let holds = |slot: u64, word: &[u8]| {
                named.contains_key(&slot) || pointer_at(slot, word).is_some()
            };
            let offset = (next.wrapping_add(space) - first) as usize;
            let held = rest.from(first, offset, holds, index.index_id());
            // The next object's start says how far this one may go. A section
            // ends where the last of them all does, and what the file holds
            // no bytes of is zero on both sides of a start.
            let length = (bound < limit && rest.is_in_file(bound.wrapping_add(space) - first))
                .then_some(bound - next);
            if held.is_none() && length.is_none_or(|length| length == 0) {
                continue;
            }
            let row = &mut rows[*at].1;
            let mut hash = Hash::new(b'O');
            hash.u64(u64_at(row, 32));
            hash.u64(held.unwrap_or(0));
            hash.u64(length.unwrap_or(u64::MAX));
            row[32..40].copy_from_slice(&hash.finish().max(1).to_le_bytes());
        }
    }
    let places = rows.into_iter().flat_map(|row| row.1).collect();
    let mut targets: Vec<(u64, u8)> = targets
        .into_iter()
        .map(|(target, width, _)| (target, width))
        .collect();
    targets.dedup();
    let (mut vtables, mut slots) = vtable_rows(image, &targets, &bound, &pointer_at);
    // MSVC virtual tables (see `virtual_table`), whose class is what the
    // locator says: the subobject's place in the complete object, the
    // type's decorated name and its class hierarchy. Each slot is a
    // function of the image.
    for (target, _) in targets.iter().filter(|(_, width)| *width == 0) {
        let Some((locator, functions)) = virtual_table(*target) else {
            continue;
        };
        let (Some(material), Some(offset)) = (
            locator_material(locator),
            pe_words(image, locator, 2).map(|words| words[1]),
        ) else {
            continue;
        };
        let mut class = Hash::new(b'M');
        class.u32(material.len() as u32);
        class.bytes(&material);
        let slot_start = (slots.len() / 8) as u32;
        for function in &functions {
            slots.extend_from_slice(&function.to_le_bytes());
        }
        vtables.extend_from_slice(&target.to_le_bytes());
        vtables.extend_from_slice(&class.finish().to_le_bytes());
        vtables.extend_from_slice(&(-i64::from(offset)).to_le_bytes());
        vtables.extend_from_slice(&slot_start.to_le_bytes());
        vtables.extend_from_slice(&(functions.len() as u32).to_le_bytes());
    }
    table_landings.sort_unstable();
    table_landings.dedup();
    let landings = table_landings
        .into_iter()
        .flat_map(|(function, target)| [function.to_le_bytes(), target.to_le_bytes()])
        .flatten()
        .collect();
    runtime.places.sort_unstable_by_key(|place| place.at);
    (places, pointers, vtables, slots, landings, cut, runtime)
}

/// Itanium virtual tables among the data the functions refer to: the word
/// before the address holds a pointer to type information whose second
/// word points to the class name, and the word before that the offset to
/// the top. Slots run while they point to code or are left for the loader
/// to fill.
fn vtable_rows(
    image: &Image,
    targets: &[(u64, u8)],
    bound: &HashMap<u64, u64>,
    pointer_at: &dyn Fn(u64, &[u8]) -> Option<u64>,
) -> (Vec<u8>, Vec<u8>) {
    let word = |address: u64| -> Option<(u64, Option<u64>)> {
        let bytes = mapped_bytes(image, address, address.checked_add(8)?);
        let bytes: [u8; 8] = bytes.try_into().ok()?;
        Some((u64::from_le_bytes(bytes), pointer_at(address, &bytes)))
    };
    // A table's address, or its start when the code adds the 16 bytes
    // itself; read directly or through a slot the loader binds to it.
    let mut addresses: Vec<u64> = targets
        .iter()
        .flat_map(|(target, _)| {
            let through = bound.get(target).copied();
            [
                Some(*target),
                Some(target.saturating_add(16)),
                through,
                through.map(|table| table.saturating_add(16)),
            ]
        })
        .flatten()
        .filter(|target| target % 8 == 0)
        .collect();
    addresses.sort_unstable();
    addresses.dedup();
    let (mut vtables, mut slots) = (Vec::new(), Vec::new());
    for address in addresses {
        let Some((top, None)) = address.checked_sub(16).and_then(word) else {
            continue;
        };
        let offset_to_top = top as i64;
        if !(-(1 << 24)..=0).contains(&offset_to_top) {
            continue;
        }
        let Some((_, Some(type_info))) = word(address - 8) else {
            continue;
        };
        let Some((_, Some(name_at))) = type_info.checked_add(8).and_then(word) else {
            continue;
        };
        // A mangled class name may be as short as two bytes ("1A").
        let name = mapped_bytes(
            image,
            name_at,
            name_at.saturating_add(MAX_STRING_BYTES as u64),
        );
        let Some(length) = name.iter().position(|byte| *byte == 0) else {
            continue;
        };
        let name = &name[..length];
        if name.is_empty() || !name.iter().all(u8::is_ascii_graphic) {
            continue;
        }
        let name = String::from_utf8_lossy(name);
        let slot_start = (slots.len() / 8) as u32;
        let (mut count, mut filled) = (0_u32, 0_u32);
        for at in 0..MAX_VTABLE_SLOTS as u64 {
            let Some((value, pointer)) = word(address + at * 8) else {
                break;
            };
            let slot = match pointer {
                Some(target) if image.is_executable_address(target) => target,
                None if value == 0 => 0,
                _ => break,
            };
            slots.extend_from_slice(&slot.to_le_bytes());
            count += 1;
            if slot != 0 {
                filled = count;
            }
        }
        // Unfilled words at the end are the next table's offset to the top.
        slots.truncate((slot_start + filled) as usize * 8);
        if filled == 0 {
            continue;
        }
        vtables.extend_from_slice(&address.to_le_bytes());
        vtables.extend_from_slice(&string_hash(&name).to_le_bytes());
        vtables.extend_from_slice(&(offset_to_top as u64).to_le_bytes());
        vtables.extend_from_slice(&slot_start.to_le_bytes());
        vtables.extend_from_slice(&filled.to_le_bytes());
    }
    (vtables, slots)
}

/// The file-backed bytes from `start` to `end`, read in mapped pages; they
/// stop where the file stops holding them.
pub(crate) fn mapped_bytes(image: &Image, start: u64, end: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    let mut at = start;
    while at < end {
        let length = (end - at).min(crate::image::MAX_MAPPED_BYTE_READ as u64) as usize;
        let Ok(read) = image.read_mapped_prefix(at, length) else {
            break;
        };
        if read.bytes.is_empty() {
            break;
        }
        at += read.bytes.len() as u64;
        let short = read.bytes.len() < length;
        bytes.extend_from_slice(&read.bytes);
        if short {
            break;
        }
    }
    bytes
}

/// The string table, by address. `with_misses` keeps the targets that read
/// as no string (hash zero), so a resumed build does not read them again.
fn string_rows(targets: &HashMap<u64, Option<u64>>, with_misses: bool) -> Vec<u8> {
    let mut rows: Vec<(u64, u64)> = targets
        .iter()
        .filter(|(_, hash)| with_misses || hash.is_some())
        .map(|(address, hash)| (*address, hash.unwrap_or(0)))
        .collect();
    rows.sort_unstable();
    let mut bytes = Vec::with_capacity(rows.len() * STRING_BYTES);
    for (address, hash) in rows {
        bytes.extend_from_slice(&address.to_le_bytes());
        bytes.extend_from_slice(&hash.to_le_bytes());
    }
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_reference_keeps_every_field() {
        for (view, indexed, through) in [
            (0, false, false),
            (0, false, true),
            (0, true, false),
            (1, false, false),
            (MAX_SWITCH_VIEW, true, false),
            (MAX_SWITCH_VIEW, true, true),
            (INSIDE, false, false),
            (FOLLOWED, false, false),
        ] {
            let reference = Reference {
                target: 0x40_2000,
                instruction: 7,
                kind: RefKind::Data,
                width: 0xff,
                view,
                indexed,
                through,
                conditional: false,
                tail: false,
            };
            let mut row = 0x40_2000_u64.to_le_bytes().to_vec();
            row.extend(7_u32.to_le_bytes());
            row.extend(reference.packed().to_le_bytes());
            let read = Reference::from_row(&row).unwrap();
            assert_eq!((read.target, read.instruction), (0x40_2000, 7));
            assert_eq!((read.kind, read.width), (RefKind::Data, 0xff));
            assert_eq!(
                (read.view, read.indexed, read.through),
                (view, indexed, through)
            );
            assert!(!read.conditional);
        }
        let mut decoded = Decoded::default();
        decoded.conditional_jump(0x40_1000);
        decoded.reference(RefKind::Jump, 0x40_1000);
        for (reference, conditional) in decoded.references.iter().zip([true, false]) {
            let mut row = 0x40_1000_u64.to_le_bytes().to_vec();
            row.extend(0_u32.to_le_bytes());
            row.extend(reference.packed().to_le_bytes());
            let read = Reference::from_row(&row).unwrap();
            assert_eq!((read.kind, read.conditional), (RefKind::Jump, conditional));
        }
    }

    #[test]
    fn zeros_that_end_a_writable_place_are_not_what_it_holds() {
        let none = |_: u64, _: &[u8]| false;
        assert_eq!(initial_bytes_end(0x1000, &[0; 12], none), 0);
        assert_eq!(initial_bytes_end(0x1000, &[0, 7, 0, 0, 0], none), 2);
        // A pointer slot whose high bytes are zeros stays whole.
        let word = [0x00, 0x40, 0x00, 0x80, 0x01, 0, 0, 0];
        let mut bytes = word.to_vec();
        bytes.extend([0; 8]);
        let slot = |at: u64| move |slot: u64, _: &[u8]| slot == at;
        assert_eq!(initial_bytes_end(0x1000, &bytes, slot(0x1000)), 8);
        // A slot the loader fills, all zeros in the file.
        assert_eq!(initial_bytes_end(0x1000, &[0; 24], slot(0x1008)), 16);
        // A place that does not start on a slot.
        assert_eq!(initial_bytes_end(0x1004, &[0; 20], slot(0x1008)), 12);
        assert_eq!(initial_bytes_end(0x1004, &[0; 20], slot(0x1000)), 0);
    }

    fn layout() -> Layout {
        Layout {
            mapped: vec![(0x40_0000, 0x80_0000)],
            immediates_can_be_addresses: true,
            relocated: None,
            image_base: None,
            copies: Vec::new(),
        }
    }

    fn x86(start: u64, bytes: &[u8]) -> Decoded {
        let mut decoded = Decoded::default();
        decode_x86(
            &layout(),
            &Slots::default(),
            64,
            start,
            bytes,
            true,
            &|_| None,
            &|_, _| false,
            &mut decoded,
        );
        decoded
    }

    /// `lea rax, [rip+d]; call rel32; mov eax, 0x1234; ret`, placed at
    /// `start` with both targets fixed in absolute terms.
    fn x86_body(start: u64, data: u64, callee: u64) -> Vec<u8> {
        let mut bytes = vec![0x48, 0x8d, 0x05];
        bytes.extend(((data as i64 - (start as i64 + 7)) as i32).to_le_bytes());
        bytes.push(0xe8);
        bytes.extend(((callee as i64 - (start as i64 + 12)) as i32).to_le_bytes());
        bytes.extend([0xb8, 0x34, 0x12, 0, 0, 0xc3, 0xcc, 0xcc, 0x90]);
        bytes
    }

    #[test]
    fn x86_tokens_do_not_depend_on_placement() {
        let first = x86(0x40_1000, &x86_body(0x40_1000, 0x60_0000, 0x40_2000));
        let moved = x86(0x40_5010, &x86_body(0x40_5010, 0x60_0100, 0x40_7000));
        let strict = |decoded: &Decoded| -> Vec<u32> {
            decoded.instructions.iter().map(|i| i.strict).collect()
        };
        assert_eq!(first.instructions.len(), 4, "padding after ret is left out");
        assert_eq!(strict(&first), strict(&moved));
        assert_eq!(first.references.len(), 2);
        assert_eq!(first.references[0].kind, RefKind::Data);
        assert_eq!(first.references[0].target, 0x60_0000);
        assert_eq!(first.references[1].kind, RefKind::Call);
        assert_eq!(first.references[1].target, 0x40_2000);
        assert_eq!(moved.references[1].target, 0x40_7000);
        assert_eq!(first.constants, vec![0x1234]);
        // Another immediate changes the strict token but not the loose one.
        let mut other = x86_body(0x40_1000, 0x60_0000, 0x40_2000);
        other[13] = 0x35;
        let other = x86(0x40_1000, &other);
        assert_ne!(strict(&first), strict(&other));
        let loose = |decoded: &Decoded| -> Vec<u32> {
            decoded.instructions.iter().map(|i| i.loose).collect()
        };
        assert_eq!(loose(&first), loose(&other));
    }

    fn a64(start: u64, words: &[u32]) -> Decoded {
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut decoded = Decoded::default();
        decode_aarch64(&layout(), start, &bytes, true, &mut decoded);
        decoded
    }

    /// `adrp x0, page; add x0, x0, #lo; bl callee; ret` at `start`.
    fn a64_body(start: u64, data: u64, callee: u64) -> Vec<u32> {
        let pages = ((data & !0xfff) as i64 - (start & !0xfff) as i64) >> 12;
        let immlo = (pages as u32) & 3;
        let immhi = ((pages as u32) >> 2) & 0x7_ffff;
        let adrp = 0x9000_0000 | (immlo << 29) | (immhi << 5);
        let add = 0x9100_0000 | (((data & 0xfff) as u32) << 10);
        let bl = 0x9400_0000 | ((((callee as i64 - (start as i64 + 8)) >> 2) as u32) & 0x03ff_ffff);
        vec![adrp, add, bl, 0xd65f_03c0, 0xd503_201f]
    }

    #[test]
    fn aarch64_page_pairs_and_calls_are_masked() {
        let first = a64(0x40_1000, &a64_body(0x40_1000, 0x60_0123, 0x40_2000));
        let moved = a64(0x40_8ff0, &a64_body(0x40_8ff0, 0x61_0456, 0x40_3000));
        let strict = |decoded: &Decoded| -> Vec<u32> {
            decoded.instructions.iter().map(|i| i.strict).collect()
        };
        assert_eq!(first.instructions.len(), 4, "the nop is padding");
        assert_eq!(strict(&first), strict(&moved));
        let targets: Vec<(RefKind, u64)> = first
            .references
            .iter()
            .map(|r| (r.kind, r.target))
            .collect();
        assert_eq!(
            targets,
            vec![(RefKind::Data, 0x60_0123), (RefKind::Call, 0x40_2000)]
        );
    }

    #[test]
    fn blocks_follow_branches() {
        // test edi, edi; je +3; mov eax, 1; ret; xor eax, eax; ret
        let decoded = x86(
            0x40_1000,
            &[
                0x85, 0xff, 0x74, 0x06, 0xb8, 1, 0, 0, 0, 0xc3, 0x31, 0xc0, 0xc3,
            ],
        );
        let blocks = decoded.blocks();
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[0].successors, [Some(1), Some(2)]);
        assert_eq!(blocks[1].successors, [None, None]);
        let (count, edges, calls, _) = shape(&blocks);
        assert_eq!((count, edges, calls), (3, 2, 0));
    }

    #[test]
    fn hostile_bytes_end_the_decode_without_panic() {
        let junk: Vec<u8> = (0..4096_u32).map(|i| (i * 7919 % 251) as u8).collect();
        let decoded = x86(0x40_1000, &junk);
        assert!(decoded.instructions.len() <= junk.len());
        let words: Vec<u32> = (0..1024_u32).map(|i| i.wrapping_mul(0x9e37_79b9)).collect();
        let decoded = a64(0x40_1000, &words);
        assert!(decoded.instructions.len() <= words.len());
        // Unknown extent: stops at the first return no branch passes.
        let mut decoded = Decoded::default();
        decode_x86(
            &layout(),
            &Slots::default(),
            64,
            0x40_1000,
            &[0x31, 0xc0, 0xc3, 0x0f, 0x0b],
            false,
            &|_| None,
            &|_, _| false,
            &mut decoded,
        );
        assert_eq!(decoded.instructions.len(), 2);
    }

    /// A unique scratch root `%TEMP%/zword-test-<name>-<pid>-<n>` made with
    /// `create_dir` (never an existing directory), the work under
    /// `<root>/work`; dropping it removes that root alone.
    struct Scratch {
        root: std::path::PathBuf,
        work: std::path::PathBuf,
    }

    impl Scratch {
        fn new(name: &str) -> Self {
            static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            #[cfg(windows)]
            let base = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap());
            #[cfg(not(windows))]
            let base = std::env::temp_dir();
            let root = base.join(format!(
                "zword-test-{name}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            ));
            crate::store::private_directory_builder(false)
                .create(&root)
                .expect("a fresh scratch root");
            let work = root.join("work");
            crate::store::private_directory_builder(false)
                .create(&work)
                .unwrap();
            Self { root, work }
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    #[test]
    fn damaged_feature_files_read_as_absent() {
        let scratch = Scratch::new("diff-features");
        let root = scratch.work.clone();
        let binary_id = "ab".repeat(32);
        let directory = object_directory(&root, &binary_id, true).unwrap();
        let file = directory.join(FILE_NAME);
        std::fs::write(&file, b"not a container").unwrap();
        assert!(load(&root, &binary_id, "x").unwrap().is_absent());
        // A verified container whose tables disagree with the header.
        let header = FeaturesHeader {
            profile: FEATURES_PROFILE.to_owned(),
            binary_id: binary_id.clone(),
            function_index_id: "x".to_owned(),
            format: "elf".to_owned(),
            architecture: "x86_64".to_owned(),
            coverage: Coverage {
                function_count: 1,
                ..Coverage::default()
            },
            tls_names: Vec::new(),
            import_tables: None,
            import_versions: Vec::new(),
            copied_imports: Vec::new(),
            fixed_segments: Vec::new(),
            lazy_plt: Vec::new(),
            defined_slots: Vec::new(),
            called_slots: Vec::new(),
            irelative: Vec::new(),
            indirect_functions: Vec::new(),
            stub_ranges: Vec::new(),
            places_cut: false,
            needed: Vec::new(),
            headerless_code: Vec::new(),
            loader_executable_bytes: 0,
            runtime_bodies: Vec::new(),
            runtime_places: Vec::new(),
            runtime_names: Vec::new(),
        };
        let mut row = vec![0_u8; FUNC_BYTES];
        row[20..24].copy_from_slice(&u32::MAX.to_le_bytes());
        nav_file::write(
            &file,
            MAGIC,
            WHAT,
            MAX_FILE_BYTES,
            &[
                &serde_json::to_vec(&header).unwrap(),
                &row,
                &[],
                &[],
                &[],
                &[],
                &[],
            ],
        )
        .unwrap();
        assert!(load(&root, &binary_id, "x").unwrap().is_absent());
        // A reference kind the format does not define.
        let mut row = vec![0_u8; FUNC_BYTES];
        row[28..32].copy_from_slice(&1_u32.to_le_bytes());
        let mut reference = vec![0_u8; REF_BYTES];
        reference[12..16].copy_from_slice(&99_u32.to_le_bytes());
        nav_file::write(
            &file,
            MAGIC,
            WHAT,
            MAX_FILE_BYTES,
            &[
                &serde_json::to_vec(&header).unwrap(),
                &row,
                &[],
                &[],
                &reference,
                &[],
                &[],
            ],
        )
        .unwrap();
        assert!(load(&root, &binary_id, "x").unwrap().is_absent());
        drop(scratch);
    }

    /// Where [`self_pointing_table`] puts its code and its table.
    const TABLE_CODE: u64 = 0x40_1000;
    const TABLE: u64 = 0x40_2000;

    /// A position-dependent executable without section headers or symbols:
    /// `lea rax, [table]; ret`, and in a read-only segment a table of
    /// `entries` addresses, each of the entry after it; the last holds zero.
    fn self_pointing_table(entries: usize) -> Vec<u8> {
        let mut bytes = vec![0_u8; 0x2000 + entries * 8];
        bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
        let mut put = |at: usize, value: &[u8]| bytes[at..at + value.len()].copy_from_slice(value);
        put(16, &2_u16.to_le_bytes()); // ET_EXEC
        put(18, &62_u16.to_le_bytes()); // EM_X86_64
        put(20, &1_u32.to_le_bytes());
        put(24, &TABLE_CODE.to_le_bytes()); // e_entry
        put(32, &64_u64.to_le_bytes()); // e_phoff
        put(52, &64_u16.to_le_bytes()); // e_ehsize
        put(54, &56_u16.to_le_bytes()); // e_phentsize
        put(56, &2_u16.to_le_bytes()); // e_phnum
        for (at, flags, offset, address, size) in [
            (64, 5_u32, 0x1000_u64, TABLE_CODE, 8_u64), // PT_LOAD, R+X
            (120, 4, 0x2000, TABLE, entries as u64 * 8), // PT_LOAD, R
        ] {
            put(at, &1_u32.to_le_bytes());
            put(at + 4, &flags.to_le_bytes());
            for (field, value) in [offset, address, address, size, size, 0x1000]
                .into_iter()
                .enumerate()
            {
                put(at + 8 + field * 8, &value.to_le_bytes());
            }
        }
        // lea rax, [rip + table]; the instruction ends at code + 7.
        put(0x1000, &[0x48, 0x8d, 0x05]);
        put(0x1003, &((TABLE - TABLE_CODE - 7) as u32).to_le_bytes());
        put(0x1007, &[0xc3]);
        for entry in 0..entries - 1 {
            put(
                0x2000 + entry * 8,
                &(TABLE + (entry as u64 + 1) * 8).to_le_bytes(),
            );
        }
        bytes
    }

    fn imported(root: &Path, bytes: &[u8]) -> (String, Image, FunctionIndex) {
        let path = root.join("input.elf");
        std::fs::write(&path, bytes).unwrap();
        let store = root.join("store");
        let input = crate::store::snapshot_input(&path, &store, 1 << 30).unwrap();
        let image = Image::open(&input.path).unwrap();
        let index =
            crate::function_index::build(&store, &input.binary_id, &input.path, &image).unwrap();
        (input.binary_id, image, index)
    }

    /// Every entry of the table is a place, which runs to the end of the
    /// table and holds every pointer after it. The lists are what the image
    /// holds, and the file is no larger than the table calls for: kept
    /// apart, 4096 lists of 2048 pointers on average took 64 MiB for these
    /// 32 KiB, and a 30 MB executable passed the bound a file is read with.
    #[test]
    fn places_of_one_table_do_not_store_their_pointers_apart() {
        const ENTRIES: usize = 4096;
        let scratch = Scratch::new("diff-features-table");
        let (binary_id, image, index) = imported(&scratch.work, &self_pointing_table(ENTRIES));
        let root = scratch.work.join("store");
        let BuildOutcome::Ready(features) =
            build_within(&root, &binary_id, &image, &index, None, 1 << 20).unwrap()
        else {
            panic!("no deadline was given");
        };
        let mut seen = 0;
        for place in &features.places {
            let Some(entry) = place
                .address
                .checked_sub(TABLE)
                .map(|offset| offset as usize / 8)
            else {
                continue;
            };
            let expected: Vec<u64> = (entry + 1..ENTRIES)
                .map(|next| TABLE + next as u64 * 8)
                .collect();
            assert_eq!(features.pointers_of(place), expected, "entry {entry}");
            seen += 1;
        }
        assert_eq!(seen, ENTRIES);
        let file = object_directory(&root, &binary_id, false)
            .unwrap()
            .join(FILE_NAME);
        // One row of 48 bytes and one pointer per entry, and the header.
        let bytes = std::fs::metadata(file).unwrap().len();
        assert!(bytes < ENTRIES as u64 * 56 + 8192, "{bytes} bytes");
    }

    /// Features above the bound they are read with are refused with the
    /// bound and their size, before the decode where the function rows alone
    /// show it, and nothing is stored.
    #[test]
    fn features_above_the_read_bound_name_it() {
        let scratch = Scratch::new("diff-features-bound");
        let (binary_id, image, index) = imported(&scratch.work, &self_pointing_table(64));
        let root = scratch.work.join("store");
        let directory = object_directory(&root, &binary_id, true).unwrap();
        for max_bytes in [FUNC_BYTES as u64 - 1, 1024] {
            let error = build_within(&root, &binary_id, &image, &index, None, max_bytes)
                .err()
                .unwrap()
                .to_string();
            assert!(
                error.contains(&format!("limit of {max_bytes} bytes")),
                "{error}"
            );
            assert!(error.contains("the diff features of this image would take"));
            assert!(!directory.join(FILE_NAME).exists());
            assert!(!directory.join(PARTIAL_NAME).exists());
        }
    }

    /// Features that were stored whole and then lost their end, or one bit
    /// in any table, are not served, and the next build replaces them.
    #[test]
    fn cut_or_changed_features_are_built_again() {
        let scratch = Scratch::new("diff-features-cut");
        let (binary_id, image, index) = imported(&scratch.work, &self_pointing_table(64));
        let root = scratch.work.join("store");
        let ready = |outcome| match outcome {
            BuildOutcome::Ready(features) => features,
            BuildOutcome::Preparing(_) => panic!("no deadline was given"),
        };
        let id = ready(build(&root, &binary_id, &image, &index, None).unwrap()).id;
        let file = object_directory(&root, &binary_id, false)
            .unwrap()
            .join(FILE_NAME);
        let whole = std::fs::read(&file).unwrap();
        let load = || load(&root, &binary_id, index.index_id()).unwrap();
        assert!(!load().is_absent());
        for length in [0, 12, whole.len() / 2, whole.len() - 1] {
            std::fs::write(&file, &whole[..length]).unwrap();
            assert!(load().is_absent(), "cut to {length} bytes");
        }
        for at in (0..whole.len()).step_by(97) {
            let mut changed = whole.clone();
            changed[at] ^= 1;
            std::fs::write(&file, changed).unwrap();
            assert!(load().is_absent(), "changed at {at}");
        }
        let again = ready(build(&root, &binary_id, &image, &index, None).unwrap());
        assert_eq!(again.id, id);
        assert!(!load().is_absent());
    }

    #[cfg(windows)]
    fn grant_world_modify(path: &Path, directory: bool) {
        let rule = if directory {
            "*S-1-1-0:(OI)(CI)(M)"
        } else {
            "*S-1-1-0:(M)"
        };
        let output = std::process::Command::new("icacls")
            .arg(path)
            .arg("/grant")
            .arg(rule)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "icacls failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[cfg(windows)]
    fn write_empty_features(root: &Path, binary_id: &str) -> std::path::PathBuf {
        let directory = object_directory(root, binary_id, true).unwrap();
        let header = FeaturesHeader {
            profile: FEATURES_PROFILE.to_owned(),
            binary_id: binary_id.to_owned(),
            function_index_id: "empty-index".to_owned(),
            format: "elf".to_owned(),
            architecture: "x86_64".to_owned(),
            coverage: Coverage::default(),
            tls_names: Vec::new(),
            import_tables: None,
            import_versions: Vec::new(),
            copied_imports: Vec::new(),
            fixed_segments: Vec::new(),
            lazy_plt: Vec::new(),
            defined_slots: Vec::new(),
            called_slots: Vec::new(),
            irelative: Vec::new(),
            indirect_functions: Vec::new(),
            stub_ranges: Vec::new(),
            places_cut: false,
            needed: Vec::new(),
            headerless_code: Vec::new(),
            loader_executable_bytes: 0,
            runtime_bodies: Vec::new(),
            runtime_places: Vec::new(),
            runtime_names: Vec::new(),
        };
        let file = directory.join(FILE_NAME);
        nav_file::write(
            &file,
            MAGIC,
            WHAT,
            MAX_FILE_BYTES,
            &[
                &serde_json::to_vec(&header).unwrap(),
                &[],
                &[],
                &[],
                &[],
                &[],
                &[],
            ],
        )
        .unwrap();
        file
    }

    #[cfg(windows)]
    #[test]
    fn local_features_reject_public_leaf_and_partial_state() {
        let scratch = Scratch::new("diff-features-public-leaf");
        let root = &scratch.work;
        let binary_id = "ab".repeat(32);
        let file = write_empty_features(root, &binary_id);
        assert_eq!(
            crate::store::trust::origin(root),
            crate::store::trust::Origin::Local
        );
        assert!(matches!(
            load(root, &binary_id, "empty-index").unwrap(),
            Stored::Ready(_)
        ));
        let partial = file.parent().unwrap().join(PARTIAL_NAME);
        let partial_header = PartialHeader {
            profile: FEATURES_PROFILE.to_owned(),
            binary_id: binary_id.clone(),
            function_index_id: "empty-index".to_owned(),
            next_function: 0,
            coverage: Coverage::default(),
        };
        nav_file::write(
            &partial,
            PARTIAL_MAGIC,
            WHAT,
            MAX_FILE_BYTES,
            &[
                &serde_json::to_vec(&partial_header).unwrap(),
                &[],
                &[],
                &[],
                &[],
                &[],
                &[],
            ],
        )
        .unwrap();
        assert!(load_partial(root, file.parent().unwrap(), &binary_id, "empty-index", 0).is_some());
        grant_world_modify(&file, false);
        grant_world_modify(&partial, false);
        assert!(load(root, &binary_id, "empty-index").unwrap().is_absent());
        assert!(load_partial(root, file.parent().unwrap(), &binary_id, "empty-index", 0).is_none());
    }

    #[cfg(windows)]
    #[test]
    fn local_features_reject_public_nested_directory() {
        let scratch = Scratch::new("diff-features-public-directory");
        let root = &scratch.work;
        let binary_id = "ab".repeat(32);
        let file = write_empty_features(root, &binary_id);
        assert!(matches!(
            load(root, &binary_id, "empty-index").unwrap(),
            Stored::Ready(_)
        ));
        grant_world_modify(file.parent().unwrap(), true);
        assert!(load(root, &binary_id, "empty-index").unwrap().is_absent());
    }
}
