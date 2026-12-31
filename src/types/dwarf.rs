//! DWARF debug-info reader: functions (with parameters, locals and their
//! simple locations), struct, union, class, enum and typedef definitions and
//! globals, from units of DWARF versions 2 to 5.
//!
//! Every byte is untrusted. All reads are checked, every count and every
//! recursion is bounded, and a malformed unit is skipped with a problem while
//! the reader goes on with the next one. The caller hands in the sections
//! already decompressed and reads build IDs itself.
//!
//! The reader is two-phase per unit: one pass over the unit's DIEs collects
//! raw functions, definitions and globals with type references as DIE
//! offsets; then the references are resolved lazily (random access to the
//! referenced DIE, memoised by offset) into [`Ty`] values, anonymous
//! definitions are merged by content and named definitions deduplicated
//! across units.

use crate::types::model::{
    DebugInfo, DebugLimits, DefKind, Encoding, Field, Function, Global, Held, HeldVar, Location,
    MAX_MEMBER_ADDRESSES, MAX_MEMBERS, MAX_TYPE_DEPTH, MAX_VIRTUALS, Sharing, Signature, Ty,
    TypeDef, Variable, Virtual, cut_debug_name, debug_name,
};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};

/// DWARF sections of one ELF (or separate debug file), already decompressed
/// by the caller. Absent = None.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sections<'a> {
    pub info: Option<&'a [u8]>,
    pub abbrev: Option<&'a [u8]>,
    pub str: Option<&'a [u8]>,
    pub line_str: Option<&'a [u8]>,
    pub str_offsets: Option<&'a [u8]>,
    pub addr: Option<&'a [u8]>,
    pub ranges: Option<&'a [u8]>,
    pub rnglists: Option<&'a [u8]>,
    /// The location lists of DWARF 2 to 4 (`.debug_loc`) and 5
    /// (`.debug_loclists`).
    pub loc: Option<&'a [u8]>,
    pub loclists: Option<&'a [u8]>,
    /// DWARF 4 `.debug_types`.
    pub types: Option<&'a [u8]>,
    /// The functions and variables the image's symbol tables define at
    /// address 0 (a freestanding image linked with its code or data at 0).
    /// An entry at 0 is real only where exactly one of these is its symbol
    /// ([`Ctx::zero_symbol`]) and no other entry claims it; else 0 is a
    /// linker's tombstone (GNU ld writes 0 for what --gc-sections removed,
    /// also where a section is at 0).
    pub at_zero: &'a [ZeroSymbol],
}

/// A function (`STT_FUNC`, `STT_GNU_IFUNC`) or variable (`STT_OBJECT`)
/// symbol at address 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZeroSymbol {
    pub name: String,
    pub function: bool,
    /// `STB_GLOBAL` or `STB_WEAK`; else `STB_LOCAL` (other bindings are
    /// not listed).
    pub global: bool,
    /// A local symbol's source file: the basename of the `STT_FILE` symbol
    /// last before it in its table; None where none is.
    pub file: Option<String>,
}

/// The last component of a path, either separator.
pub fn basename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Symbols at 0 read at most: one image places few things at one address.
pub const MAX_ZERO_SYMBOLS: usize = 4096;

/// The target architecture, for register names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Arch {
    X86_64,
    X86,
    Aarch64,
    Arm,
    Other,
}

const X86_64_REGS: [&str; 33] = [
    "rax", "rdx", "rcx", "rbx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15", "rip", "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5", "xmm6", "xmm7", "xmm8",
    "xmm9", "xmm10", "xmm11", "xmm12", "xmm13", "xmm14", "xmm15",
];
const X86_REGS: [&str; 9] = [
    "eax", "ecx", "edx", "ebx", "esp", "ebp", "esi", "edi", "eip",
];
const X86_XMM: [&str; 8] = [
    "xmm0", "xmm1", "xmm2", "xmm3", "xmm4", "xmm5", "xmm6", "xmm7",
];
const AARCH64_X: [&str; 32] = [
    "x0", "x1", "x2", "x3", "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14",
    "x15", "x16", "x17", "x18", "x19", "x20", "x21", "x22", "x23", "x24", "x25", "x26", "x27",
    "x28", "x29", "x30", "sp",
];
const AARCH64_V: [&str; 32] = [
    "v0", "v1", "v2", "v3", "v4", "v5", "v6", "v7", "v8", "v9", "v10", "v11", "v12", "v13", "v14",
    "v15", "v16", "v17", "v18", "v19", "v20", "v21", "v22", "v23", "v24", "v25", "v26", "v27",
    "v28", "v29", "v30", "v31",
];
const ARM_R: [&str; 16] = [
    "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "r13", "r14",
    "r15",
];
const ARM_D: [&str; 32] = [
    "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7", "d8", "d9", "d10", "d11", "d12", "d13", "d14",
    "d15", "d16", "d17", "d18", "d19", "d20", "d21", "d22", "d23", "d24", "d25", "d26", "d27",
    "d28", "d29", "d30", "d31",
];

/// Register name for a DWARF register number.
pub fn register_name(arch: Arch, number: u16) -> Option<&'static str> {
    let n = number as usize;
    match arch {
        Arch::X86_64 => X86_64_REGS.get(n).copied(),
        Arch::X86 => match n {
            0..=8 => X86_REGS.get(n).copied(),
            21..=28 => X86_XMM.get(n - 21).copied(),
            _ => None,
        },
        Arch::Aarch64 => match n {
            0..=31 => AARCH64_X.get(n).copied(),
            64..=95 => AARCH64_V.get(n - 64).copied(),
            _ => None,
        },
        Arch::Arm => match n {
            0..=15 => ARM_R.get(n).copied(),
            256..=287 => ARM_D.get(n - 256).copied(),
            _ => None,
        },
        Arch::Other => None,
    }
}

// ---------------------------------------------------------------------------
// Constants

const MAX_NESTING: usize = 256;
/// Bytes of the scope prefix kept whole ([`Ctx::push_prefix`]).
const MAX_PREFIX_BYTES: usize = 4 * crate::types::model::MAX_DEBUG_NAME_BYTES;
const MAX_ABBREV_ATTRS: usize = 256;
const MAX_ABBREVS_PER_TABLE: usize = 1 << 20;
const MAX_RANGES: usize = 4096;
/// Places in the frame one variable is followed through.
const MAX_FRAME_PIECES: usize = 256;
/// Times the bytes of the location lists are read, all variables together:
/// a compiler writes a list for one variable, or for a few that move alike.
const MAX_LIST_READS: usize = 4;
const MAX_CHAIN: usize = 8;
const MAX_DUPLICATE_DEFS: usize = 64;
const MAX_SIGNATURES: usize = 1 << 22;
const MAX_CHILDREN: usize = MAX_MEMBERS;
/// Nodes of one type expression.
const MAX_TY_NODES: usize = 1024;
/// Raw definitions, functions and globals collected from one unit before
/// they are resolved and merged: the caller's item limit, and at least
/// 65,536 so that a small limit keeps choosing among a whole unit as
/// before. The DIE limit (50 million by default) was the only bound, and a
/// compressed `.debug_info` of one-byte structure DIEs reached it at about
/// 136 bytes of vector a DIE. A unit over this is cut there, counted as
/// truncated, and the next unit is read.
fn max_unit_items(limits: &DebugLimits) -> usize {
    limits.max_items.max(1 << 16)
}

/// Nodes of a type expression.
fn ty_nodes(t: &Ty) -> usize {
    1 + match t {
        Ty::Pointer { to, .. } => ty_nodes(to),
        Ty::Array { of, .. } => ty_nodes(of),
        Ty::Qualified { ty, .. } => ty_nodes(ty),
        Ty::Function(sig) => {
            sig.ret.as_ref().map_or(0, ty_nodes)
                + sig.params.iter().map(|p| ty_nodes(&p.1)).sum::<usize>()
        }
        Ty::Void | Ty::Base { .. } | Ty::Named { .. } | Ty::Unknown { .. } => 0,
    }
}

mod tag {
    pub const ARRAY_TYPE: u16 = 0x01;
    pub const CLASS_TYPE: u16 = 0x02;
    pub const ENUMERATION_TYPE: u16 = 0x04;
    pub const FORMAL_PARAMETER: u16 = 0x05;
    pub const LEXICAL_BLOCK: u16 = 0x0b;
    pub const MEMBER: u16 = 0x0d;
    pub const POINTER_TYPE: u16 = 0x0f;
    pub const REFERENCE_TYPE: u16 = 0x10;
    pub const COMPILE_UNIT: u16 = 0x11;
    pub const STRUCTURE_TYPE: u16 = 0x13;
    pub const SUBROUTINE_TYPE: u16 = 0x15;
    pub const TYPEDEF: u16 = 0x16;
    pub const UNION_TYPE: u16 = 0x17;
    pub const UNSPECIFIED_PARAMETERS: u16 = 0x18;
    pub const INHERITANCE: u16 = 0x1c;
    #[allow(dead_code)]
    pub const INLINED_SUBROUTINE: u16 = 0x1d;
    pub const CALL_SITE: u16 = 0x48;
    pub const GNU_CALL_SITE: u16 = 0x4109;
    pub const PTR_TO_MEMBER_TYPE: u16 = 0x1f;
    pub const SUBRANGE_TYPE: u16 = 0x21;
    pub const BASE_TYPE: u16 = 0x24;
    pub const CONST_TYPE: u16 = 0x26;
    pub const ENUMERATOR: u16 = 0x28;
    pub const SUBPROGRAM: u16 = 0x2e;
    pub const VARIABLE: u16 = 0x34;
    pub const VOLATILE_TYPE: u16 = 0x35;
    pub const RESTRICT_TYPE: u16 = 0x37;
    pub const NAMESPACE: u16 = 0x39;
    pub const UNSPECIFIED_TYPE: u16 = 0x3b;
    pub const PARTIAL_UNIT: u16 = 0x3c;
    pub const TYPE_UNIT: u16 = 0x41;
    pub const RVALUE_REFERENCE_TYPE: u16 = 0x42;
    pub const ATOMIC_TYPE: u16 = 0x47;
    pub const IMMUTABLE_TYPE: u16 = 0x4b;
}

mod at {
    pub const LOCATION: u16 = 0x02;
    pub const PRODUCER: u16 = 0x25;
    pub const NAME: u16 = 0x03;
    pub const BYTE_SIZE: u16 = 0x0b;
    pub const BIT_OFFSET: u16 = 0x0c;
    pub const BIT_SIZE: u16 = 0x0d;
    pub const LOW_PC: u16 = 0x11;
    pub const HIGH_PC: u16 = 0x12;
    pub const CONST_VALUE: u16 = 0x1c;
    pub const LOWER_BOUND: u16 = 0x22;
    pub const UPPER_BOUND: u16 = 0x2f;
    pub const ABSTRACT_ORIGIN: u16 = 0x31;
    pub const ARTIFICIAL: u16 = 0x34;
    pub const CALLING_CONVENTION: u16 = 0x36;
    pub const COUNT: u16 = 0x37;
    pub const DATA_MEMBER_LOCATION: u16 = 0x38;
    pub const VTABLE_ELEM_LOCATION: u16 = 0x4d;
    pub const DECLARATION: u16 = 0x3c;
    pub const ENCODING: u16 = 0x3e;
    pub const EXTERNAL: u16 = 0x3f;
    pub const PROTOTYPED: u16 = 0x27;
    pub const FRAME_BASE: u16 = 0x40;
    pub const SPECIFICATION: u16 = 0x47;
    pub const TYPE: u16 = 0x49;
    pub const ENTRY_PC: u16 = 0x52;
    pub const RANGES: u16 = 0x55;
    pub const DATA_BIT_OFFSET: u16 = 0x6b;
    pub const LINKAGE_NAME: u16 = 0x6e;
    pub const SIGNATURE: u16 = 0x69;
    pub const STR_OFFSETS_BASE: u16 = 0x72;
    pub const ADDR_BASE: u16 = 0x73;
    pub const RNGLISTS_BASE: u16 = 0x74;
    pub const LOCLISTS_BASE: u16 = 0x8c;
    pub const DWO_NAME: u16 = 0x76;
    pub const ALIGNMENT: u16 = 0x88;
    pub const MIPS_LINKAGE_NAME: u16 = 0x2007;
    pub const GNU_DWO_NAME: u16 = 0x2130;
    pub const GNU_RANGES_BASE: u16 = 0x2132;
    pub const GNU_ADDR_BASE: u16 = 0x2133;
}

mod form {
    pub const ADDR: u16 = 0x01;
    pub const BLOCK2: u16 = 0x03;
    pub const BLOCK4: u16 = 0x04;
    pub const DATA2: u16 = 0x05;
    pub const DATA4: u16 = 0x06;
    pub const DATA8: u16 = 0x07;
    pub const STRING: u16 = 0x08;
    pub const BLOCK: u16 = 0x09;
    pub const BLOCK1: u16 = 0x0a;
    pub const DATA1: u16 = 0x0b;
    pub const FLAG: u16 = 0x0c;
    pub const SDATA: u16 = 0x0d;
    pub const STRP: u16 = 0x0e;
    pub const UDATA: u16 = 0x0f;
    pub const REF_ADDR: u16 = 0x10;
    pub const REF1: u16 = 0x11;
    pub const REF2: u16 = 0x12;
    pub const REF4: u16 = 0x13;
    pub const REF8: u16 = 0x14;
    pub const REF_UDATA: u16 = 0x15;
    pub const INDIRECT: u16 = 0x16;
    pub const SEC_OFFSET: u16 = 0x17;
    pub const EXPRLOC: u16 = 0x18;
    pub const FLAG_PRESENT: u16 = 0x19;
    pub const STRX: u16 = 0x1a;
    pub const ADDRX: u16 = 0x1b;
    pub const REF_SUP4: u16 = 0x1c;
    pub const STRP_SUP: u16 = 0x1d;
    pub const DATA16: u16 = 0x1e;
    pub const LINE_STRP: u16 = 0x1f;
    pub const REF_SIG8: u16 = 0x20;
    pub const IMPLICIT_CONST: u16 = 0x21;
    pub const LOCLISTX: u16 = 0x22;
    pub const RNGLISTX: u16 = 0x23;
    pub const REF_SUP8: u16 = 0x24;
    pub const STRX1: u16 = 0x25;
    pub const STRX2: u16 = 0x26;
    pub const STRX3: u16 = 0x27;
    pub const STRX4: u16 = 0x28;
    pub const ADDRX1: u16 = 0x29;
    pub const ADDRX2: u16 = 0x2a;
    pub const ADDRX3: u16 = 0x2b;
    pub const ADDRX4: u16 = 0x2c;
    pub const GNU_ADDR_INDEX: u16 = 0x1f01;
    pub const GNU_STR_INDEX: u16 = 0x1f02;
    pub const GNU_REF_ALT: u16 = 0x1f20;
    pub const GNU_STRP_ALT: u16 = 0x1f21;
}

mod op {
    pub const DEREF: u8 = 0x06;
    pub const CONSTU: u8 = 0x10;
    pub const ADDR: u8 = 0x03;
    pub const PLUS_UCONST: u8 = 0x23;
    pub const REG0: u8 = 0x50;
    pub const REG31: u8 = 0x6f;
    pub const BREG0: u8 = 0x70;
    pub const BREG31: u8 = 0x8f;
    pub const REGX: u8 = 0x90;
    pub const FBREG: u8 = 0x91;
    pub const BREGX: u8 = 0x92;
    pub const PIECE: u8 = 0x93;
    pub const NOP: u8 = 0x96;
    pub const CALL_FRAME_CFA: u8 = 0x9c;
    pub const IMPLICIT_VALUE: u8 = 0x9e;
    pub const STACK_VALUE: u8 = 0x9f;
    pub const IMPLICIT_POINTER: u8 = 0xa0;
    pub const ENTRY_VALUE: u8 = 0xa3;
    pub const GNU_UNINIT: u8 = 0xf0;
    pub const GNU_IMPLICIT_POINTER: u8 = 0xf2;
    pub const GNU_ENTRY_VALUE: u8 = 0xf3;
    pub const ADDRX: u8 = 0xa1;
    pub const GNU_ADDR_INDEX: u8 = 0xfb;
}

// ---------------------------------------------------------------------------
// Byte reader

type R<T> = Result<T, &'static str>;

#[derive(Clone, Copy)]
struct Rd<'a> {
    buf: &'a [u8],
    pos: usize,
    le: bool,
}

impl<'a> Rd<'a> {
    fn new(buf: &'a [u8], pos: usize, le: bool) -> Self {
        Rd { buf, pos, le }
    }
    fn take(&mut self, n: usize) -> R<&'a [u8]> {
        let end = self.pos.checked_add(n).ok_or("length overflow")?;
        let s = self.buf.get(self.pos..end).ok_or("read past the end")?;
        self.pos = end;
        Ok(s)
    }
    fn u8(&mut self) -> R<u8> {
        Ok(self.take(1)?[0])
    }
    fn un(&mut self, n: usize) -> R<u64> {
        let s = self.take(n)?;
        let mut v: u64 = 0;
        if self.le {
            for (i, b) in s.iter().enumerate() {
                v |= (*b as u64) << (8 * i);
            }
        } else {
            for b in s {
                v = (v << 8) | *b as u64;
            }
        }
        Ok(v)
    }
    fn u16(&mut self) -> R<u16> {
        Ok(self.un(2)? as u16)
    }
    fn u32(&mut self) -> R<u32> {
        Ok(self.un(4)? as u32)
    }
    fn u64(&mut self) -> R<u64> {
        self.un(8)
    }
    fn uleb(&mut self) -> R<u64> {
        let mut v: u64 = 0;
        for i in 0..10 {
            let b = self.u8()?;
            let low = (b & 0x7f) as u64;
            if i == 9 && low > 1 {
                return Err("LEB128 overflow");
            }
            v |= low << (7 * i);
            if b & 0x80 == 0 {
                return Ok(v);
            }
        }
        Err("LEB128 too long")
    }
    fn sleb(&mut self) -> R<i64> {
        let mut v: i64 = 0;
        let mut shift = 0u32;
        for i in 0..10 {
            let b = self.u8()?;
            let low = (b & 0x7f) as i64;
            if i == 9 && !(low == 0 || low == 0x7f) {
                return Err("LEB128 overflow");
            }
            v |= low.wrapping_shl(shift);
            shift += 7;
            if b & 0x80 == 0 {
                if shift < 64 && b & 0x40 != 0 {
                    v |= (-1i64).wrapping_shl(shift);
                }
                return Ok(v);
            }
        }
        Err("LEB128 too long")
    }
    fn offset(&mut self, dwarf64: bool) -> R<u64> {
        if dwarf64 {
            self.u64()
        } else {
            Ok(self.u32()? as u64)
        }
    }
    fn cstr(&mut self) -> R<&'a [u8]> {
        let rest = self.buf.get(self.pos..).ok_or("read past the end")?;
        let n = rest
            .iter()
            .position(|b| *b == 0)
            .ok_or("unterminated string")?;
        let s = &rest[..n];
        self.pos += n + 1;
        Ok(s)
    }
    fn at_end(&self) -> bool {
        self.pos >= self.buf.len()
    }
}

fn cstr_at(sec: Option<&[u8]>, off: u64) -> Option<&[u8]> {
    let sec = sec?;
    let off = usize::try_from(off).ok()?;
    let rest = sec.get(off..)?;
    let n = rest.iter().position(|b| *b == 0)?;
    rest.get(..n)
}

// ---------------------------------------------------------------------------
// Units and abbreviations

const SECT_INFO: u8 = 0;
const SECT_TYPES: u8 = 1;

/// A DIE by section and absolute offset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct DieRef {
    sect: u8,
    off: u64,
}

#[derive(Debug, Clone, Copy)]
struct Unit {
    sect: u8,
    off: u64,
    end: usize,
    die_start: usize,
    version: u16,
    unit_type: u8,
    addr_size: u8,
    dwarf64: bool,
    abbrev: usize,
    str_offsets_base: Option<u64>,
    addr_base: Option<u64>,
    rnglists_base: Option<u64>,
    loclists_base: Option<u64>,
    base_addr: Option<u64>,
    type_die: Option<u64>,
    signature: Option<u64>,
    /// The header and root were read; DIEs can be parsed.
    ok: bool,
}

impl Unit {
    /// A type or partial unit: other units refer into it, so its qualified
    /// names are kept for the whole read.
    fn shared(&self) -> bool {
        self.type_die.is_some() || self.unit_type == UT_PARTIAL
    }
}

const UT_COMPILE: u8 = 1;
const UT_TYPE: u8 = 2;
const UT_PARTIAL: u8 = 3;
const UT_SKELETON: u8 = 4;
const UT_SPLIT_COMPILE: u8 = 5;
const UT_SPLIT_TYPE: u8 = 6;

#[derive(Debug, Clone, Copy)]
struct AttrSpec {
    name: u16,
    form: u16,
    implicit: i64,
}

#[derive(Debug, Clone, Copy)]
struct Abbrev {
    tag: u16,
    children: bool,
    start: u32,
    len: u32,
}

#[derive(Debug, Default)]
struct AbbrevTable {
    list: Vec<Abbrev>,
    specs: Vec<AttrSpec>,
    /// code -> index + 1 (0: none), when the codes are dense.
    dense: Vec<u32>,
    sparse: HashMap<u64, u32>,
}

impl AbbrevTable {
    fn get(&self, code: u64) -> Option<&Abbrev> {
        let dense = usize::try_from(code).ok().and_then(|c| self.dense.get(c));
        let i = match dense {
            Some(i) => *i,
            None => *self.sparse.get(&code)?,
        };
        if i == 0 {
            None
        } else {
            self.list.get(i as usize - 1)
        }
    }

    fn parse(sec: &[u8], off: u64, le: bool) -> R<AbbrevTable> {
        let off = usize::try_from(off).map_err(|_| "abbreviation offset out of range")?;
        if off >= sec.len() {
            return Err("abbreviation offset past the end");
        }
        let mut r = Rd::new(sec, off, le);
        let mut t = AbbrevTable::default();
        let mut codes: Vec<u64> = Vec::new();
        loop {
            let code = r.uleb()?;
            if code == 0 {
                break;
            }
            if t.list.len() >= MAX_ABBREVS_PER_TABLE {
                return Err("too many abbreviations");
            }
            let tg = r.uleb()?;
            let children = r.u8()? != 0;
            let start = t.specs.len();
            let mut n = 0usize;
            loop {
                let name = r.uleb()?;
                let fm = r.uleb()?;
                if name == 0 && fm == 0 {
                    break;
                }
                n += 1;
                if n > MAX_ABBREV_ATTRS {
                    return Err("too many attributes in an abbreviation");
                }
                let implicit = if fm == form::IMPLICIT_CONST as u64 {
                    r.sleb()?
                } else {
                    0
                };
                t.specs.push(AttrSpec {
                    name: u16::try_from(name).unwrap_or(0xffff),
                    form: u16::try_from(fm).map_err(|_| "unknown attribute form")?,
                    implicit,
                });
            }
            t.list.push(Abbrev {
                tag: u16::try_from(tg).unwrap_or(0xffff),
                children,
                start: start as u32,
                len: n as u32,
            });
            codes.push(code);
        }
        let max = codes.iter().copied().max().unwrap_or(0);
        if max <= (4 * codes.len() as u64 + 64) && max < (1 << 22) {
            t.dense = vec![0u32; max as usize + 1];
            for (i, c) in codes.iter().enumerate() {
                if t.dense[*c as usize] == 0 {
                    t.dense[*c as usize] = i as u32 + 1;
                }
            }
        } else {
            for (i, c) in codes.iter().enumerate() {
                t.sparse.entry(*c).or_insert(i as u32 + 1);
            }
        }
        Ok(t)
    }
}

#[derive(Debug, Clone, Copy)]
enum Val<'a> {
    U(u64),
    S(i64),
    Addr(u64),
    AddrX(u64),
    Str(&'a [u8]),
    StrX(u64),
    Ref(DieRef),
    Sig(u64),
    Block(&'a [u8]),
    Flag(bool),
    SecOff(u64),
    LocX(u64),
    RngX(u64),
    /// A form whose value lives elsewhere (supplementary file) or is not
    /// used (data16).
    Unavailable,
}

#[derive(Debug, Clone, Copy)]
struct Attr<'a> {
    name: u16,
    form: u16,
    val: Val<'a>,
}

struct Die<'a> {
    tag: u16,
    children: bool,
    next: usize,
    attrs: Vec<Attr<'a>>,
}

fn find<'b, 'a>(attrs: &'b [Attr<'a>], name: u16) -> Option<&'b Attr<'a>> {
    attrs.iter().find(|a| a.name == name)
}

fn has_flag(attrs: &[Attr], name: u16) -> bool {
    match find(attrs, name).map(|a| a.val) {
        Some(Val::Flag(b)) => b,
        Some(Val::U(v)) => v != 0,
        _ => false,
    }
}

fn ref_of(attrs: &[Attr], name: u16) -> Option<RefOrSig> {
    match find(attrs, name)?.val {
        Val::Ref(r) => Some(RefOrSig::Ref(r)),
        Val::Sig(s) => Some(RefOrSig::Sig(s)),
        // A reference into a supplementary file (DW_FORM_ref_sup*,
        // DW_FORM_GNU_ref_alt) or of a class this reader does not follow.
        _ => Some(RefOrSig::Missing),
    }
}

#[derive(Debug, Clone, Copy)]
enum RefOrSig {
    Ref(DieRef),
    Sig(u64),
    Missing,
}

/// A constant attribute as unsigned.
fn const_u(a: &Attr) -> Option<u64> {
    match a.val {
        Val::U(v) => Some(v),
        Val::S(v) => u64::try_from(v).ok(),
        _ => None,
    }
}

/// A constant attribute as signed: dataN is sign-extended from its size.
fn const_s_ext(a: &Attr) -> Option<i64> {
    match a.val {
        Val::S(v) => Some(v),
        Val::U(v) => Some(match a.form {
            form::DATA1 => v as u8 as i8 as i64,
            form::DATA2 => v as u16 as i16 as i64,
            form::DATA4 => v as u32 as i32 as i64,
            _ => v as i64,
        }),
        _ => None,
    }
}

/// Immutable view of the input: sections, units, abbreviation tables and
/// the type signature map.
struct Reader<'a> {
    s: Sections<'a>,
    le: bool,
    arch: Arch,
    units: Vec<Unit>,
    /// Indices into `units` per section, ordered by offset.
    by_sect: [Vec<usize>; 2],
    tables: Vec<AbbrevTable>,
    sigs: HashMap<u64, DieRef>,
    /// The hashes of the names [`debug_name`] or [`cut_debug_name`] cut.
    names_cut: RefCell<HashSet<u64>>,
    /// Bytes [`list_pieces`] may still read ([`list_budget`]).
    list_bytes: Cell<usize>,
}

/// The bytes of location lists read of a file with the sections `s`. Many
/// variables may name one long list: without a bound the work is the
/// product of the two.
fn list_budget(s: &Sections) -> usize {
    let bytes = s.loc.map_or(0, <[u8]>::len) + s.loclists.map_or(0, <[u8]>::len);
    bytes.saturating_mul(MAX_LIST_READS)
}

impl<'a> Reader<'a> {
    fn sect(&self, s: u8) -> &'a [u8] {
        let v = if s == SECT_INFO {
            self.s.info
        } else {
            self.s.types
        };
        v.unwrap_or(&[])
    }

    fn unit_of(&self, r: DieRef) -> Option<&Unit> {
        let list = self.by_sect.get(r.sect as usize)?;
        let i = list.partition_point(|&ui| self.units[ui].off <= r.off);
        if i == 0 {
            return None;
        }
        let u = self.units.get(*list.get(i - 1)?)?;
        if u.ok && (r.off as usize) >= u.die_start && (r.off as usize) < u.end {
            Some(u)
        } else {
            None
        }
    }

    fn read_form(
        &self,
        u: &Unit,
        r: &mut Rd<'a>,
        fm: u16,
        implicit: i64,
        indirect: bool,
    ) -> R<Val<'a>> {
        let os = u.dwarf64;
        Ok(match fm {
            form::ADDR => Val::Addr(r.un(u.addr_size as usize)?),
            form::BLOCK1 => {
                let n = r.u8()? as usize;
                Val::Block(r.take(n)?)
            }
            form::BLOCK2 => {
                let n = r.u16()? as usize;
                Val::Block(r.take(n)?)
            }
            form::BLOCK4 => {
                let n = r.u32()? as usize;
                Val::Block(r.take(n)?)
            }
            form::BLOCK | form::EXPRLOC => {
                let n = usize::try_from(r.uleb()?).map_err(|_| "block too long")?;
                Val::Block(r.take(n)?)
            }
            form::DATA1 => Val::U(r.u8()? as u64),
            form::DATA2 => Val::U(r.u16()? as u64),
            form::DATA4 => Val::U(r.u32()? as u64),
            form::DATA8 => Val::U(r.u64()?),
            form::DATA16 => {
                r.take(16)?;
                Val::Unavailable
            }
            form::SDATA => Val::S(r.sleb()?),
            form::UDATA => Val::U(r.uleb()?),
            form::IMPLICIT_CONST => Val::S(implicit),
            form::STRING => Val::Str(r.cstr()?),
            form::STRP => match cstr_at(self.s.str, r.offset(os)?) {
                Some(s) => Val::Str(s),
                None => Val::Unavailable,
            },
            form::LINE_STRP => match cstr_at(self.s.line_str, r.offset(os)?) {
                Some(s) => Val::Str(s),
                None => Val::Unavailable,
            },
            form::STRP_SUP | form::GNU_STRP_ALT => {
                r.offset(os)?;
                Val::Unavailable
            }
            form::STRX | form::GNU_STR_INDEX => Val::StrX(r.uleb()?),
            form::STRX1 => Val::StrX(r.u8()? as u64),
            form::STRX2 => Val::StrX(r.u16()? as u64),
            form::STRX3 => Val::StrX(r.un(3)?),
            form::STRX4 => Val::StrX(r.u32()? as u64),
            form::ADDRX | form::GNU_ADDR_INDEX => Val::AddrX(r.uleb()?),
            form::ADDRX1 => Val::AddrX(r.u8()? as u64),
            form::ADDRX2 => Val::AddrX(r.u16()? as u64),
            form::ADDRX3 => Val::AddrX(r.un(3)?),
            form::ADDRX4 => Val::AddrX(r.u32()? as u64),
            form::FLAG => Val::Flag(r.u8()? != 0),
            form::FLAG_PRESENT => Val::Flag(true),
            form::REF1 | form::REF2 | form::REF4 | form::REF8 | form::REF_UDATA => {
                let v = match fm {
                    form::REF1 => r.u8()? as u64,
                    form::REF2 => r.u16()? as u64,
                    form::REF4 => r.u32()? as u64,
                    form::REF8 => r.u64()?,
                    _ => r.uleb()?,
                };
                match u.off.checked_add(v) {
                    Some(off) => Val::Ref(DieRef { sect: u.sect, off }),
                    None => Val::Unavailable,
                }
            }
            form::REF_ADDR => {
                let v = if u.version <= 2 {
                    r.un(u.addr_size as usize)?
                } else {
                    r.offset(os)?
                };
                Val::Ref(DieRef {
                    sect: SECT_INFO,
                    off: v,
                })
            }
            form::REF_SIG8 => Val::Sig(r.u64()?),
            form::REF_SUP4 => {
                r.u32()?;
                Val::Unavailable
            }
            form::REF_SUP8 => {
                r.u64()?;
                Val::Unavailable
            }
            form::GNU_REF_ALT => {
                r.offset(os)?;
                Val::Unavailable
            }
            form::SEC_OFFSET => Val::SecOff(r.offset(os)?),
            form::LOCLISTX => Val::LocX(r.uleb()?),
            form::RNGLISTX => Val::RngX(r.uleb()?),
            form::INDIRECT => {
                if indirect {
                    return Err("nested DW_FORM_indirect");
                }
                let f = u16::try_from(r.uleb()?).map_err(|_| "unknown attribute form")?;
                if f == form::IMPLICIT_CONST {
                    return Err("DW_FORM_implicit_const through DW_FORM_indirect");
                }
                return self.read_form(u, r, f, 0, true);
            }
            _ => return Err("unknown attribute form"),
        })
    }

    /// Parse one DIE at `pos` into `out`. `Ok(None)` is a null entry
    /// (`next` in the second tuple slot).
    fn parse_die(
        &self,
        u: &Unit,
        pos: usize,
        out: &mut Vec<Attr<'a>>,
    ) -> R<(Option<(u16, bool)>, usize)> {
        out.clear();
        let sec = self.sect(u.sect);
        let body = sec.get(..u.end).ok_or("unit past the end")?;
        let mut r = Rd::new(body, pos, self.le);
        let code = r.uleb()?;
        if code == 0 {
            return Ok((None, r.pos));
        }
        let t = self.tables.get(u.abbrev).ok_or("no abbreviation table")?;
        let ab = t.get(code).ok_or("unknown abbreviation code")?;
        let start = ab.start as usize;
        let specs = t
            .specs
            .get(start..start + ab.len as usize)
            .ok_or("bad abbreviation")?;
        for sp in specs {
            let val = self.read_form(u, &mut r, sp.form, sp.implicit, false)?;
            out.push(Attr {
                name: sp.name,
                form: sp.form,
                val,
            });
        }
        Ok((Some((ab.tag, ab.children)), r.pos))
    }

    fn die_at(&self, d: DieRef) -> Option<(Unit, Die<'a>)> {
        let u = *self.unit_of(d)?;
        let mut attrs = Vec::new();
        let (h, next) = self.parse_die(&u, d.off as usize, &mut attrs).ok()?;
        let (tag, children) = h?;
        Some((
            u,
            Die {
                tag,
                children,
                next,
                attrs,
            },
        ))
    }

    fn resolve_ref(&self, r: RefOrSig) -> Option<DieRef> {
        match r {
            RefOrSig::Ref(d) => Some(d),
            RefOrSig::Sig(s) => self.sigs.get(&s).copied(),
            RefOrSig::Missing => None,
        }
    }

    /// Skip the children of a DIE whose children start at `pos`; returns
    /// the position after the terminating null entry.
    fn skip_children(&self, u: &Unit, mut pos: usize, budget: &mut usize) -> Option<usize> {
        let mut depth = 1usize;
        let mut attrs = Vec::new();
        while depth > 0 {
            if *budget == 0 {
                return None;
            }
            *budget -= 1;
            let (h, next) = self.parse_die(u, pos, &mut attrs).ok()?;
            if next <= pos {
                return None;
            }
            pos = next;
            match h {
                None => depth -= 1,
                Some((_, true)) => {
                    depth += 1;
                    if depth > MAX_NESTING {
                        return None;
                    }
                }
                Some(_) => {}
            }
        }
        Some(pos)
    }

    /// The direct children of a DIE (bounded).
    fn children(&self, u: &Unit, die: &Die<'a>) -> Vec<(DieRef, Die<'a>)> {
        self.children_counted(u, die, &mut 0)
    }

    /// [`Self::children`], adding the DIEs it parsed or skipped to `parsed`
    /// (up to `MAX_CHILDREN` x 17 for one call), for callers that charge
    /// the work to a budget.
    fn children_counted(
        &self,
        u: &Unit,
        die: &Die<'a>,
        parsed: &mut usize,
    ) -> Vec<(DieRef, Die<'a>)> {
        let mut out = Vec::new();
        if !die.children {
            return out;
        }
        let mut pos = die.next;
        const SKIP_BUDGET: usize = MAX_CHILDREN * 16;
        let mut budget = SKIP_BUDGET;
        while out.len() < MAX_CHILDREN {
            *parsed += 1;
            let mut attrs = Vec::new();
            let Ok((h, next)) = self.parse_die(u, pos, &mut attrs) else {
                break;
            };
            if next <= pos {
                break;
            }
            let Some((tag, children)) = h else { break };
            let here = DieRef {
                sect: u.sect,
                off: pos as u64,
            };
            let mut after = next;
            if children {
                match self.skip_children(u, next, &mut budget) {
                    Some(p) => after = p,
                    None => {
                        out.push((
                            here,
                            Die {
                                tag,
                                children,
                                next,
                                attrs,
                            },
                        ));
                        break;
                    }
                }
            }
            out.push((
                here,
                Die {
                    tag,
                    children,
                    next,
                    attrs,
                },
            ));
            pos = after;
        }
        *parsed += SKIP_BUDGET - budget.min(SKIP_BUDGET);
        out
    }

    fn string(&self, u: &Unit, v: Val<'a>) -> Option<&'a [u8]> {
        match v {
            Val::Str(s) => Some(s),
            Val::StrX(i) => {
                let sec = self.s.str_offsets?;
                let os: u64 = if u.dwarf64 { 8 } else { 4 };
                let base = u.str_offsets_base.unwrap_or(if u.dwarf64 { 16 } else { 8 });
                let off = base.checked_add(i.checked_mul(os)?)?;
                let mut r = Rd::new(sec, usize::try_from(off).ok()?, self.le);
                let so = r.offset(u.dwarf64).ok()?;
                cstr_at(self.s.str, so)
            }
            _ => None,
        }
    }

    fn name(&self, u: &Unit, attrs: &[Attr<'a>], at_name: u16) -> Option<String> {
        let a = find(attrs, at_name)?;
        self.string(u, a.val).map(|bytes| {
            let (name, cut) = debug_name(bytes);
            if let Some(hash) = cut {
                self.names_cut.borrow_mut().insert(hash);
            }
            name
        })
    }

    fn addr_index(&self, u: &Unit, i: u64) -> Option<u64> {
        let sec = self.s.addr?;
        let base = u.addr_base.unwrap_or(if u.dwarf64 { 16 } else { 8 });
        let off = base.checked_add(i.checked_mul(u.addr_size as u64)?)?;
        let mut r = Rd::new(sec, usize::try_from(off).ok()?, self.le);
        r.un(u.addr_size as usize).ok()
    }

    fn address(&self, u: &Unit, v: Val<'a>) -> Option<u64> {
        match v {
            Val::Addr(a) => Some(a),
            Val::AddrX(i) => self.addr_index(u, i),
            _ => None,
        }
    }

    /// The code range of a DIE: its entry and one past the end of the
    /// contiguous range holding the entry. None when it has no code.
    fn code_range(&self, u: &Unit, attrs: &[Attr<'a>]) -> Option<(u64, Option<u64>)> {
        if let Some(lo) = find(attrs, at::LOW_PC) {
            let low = self.address(u, lo.val)?;
            let high = find(attrs, at::HIGH_PC).and_then(|h| match h.val {
                Val::Addr(_) | Val::AddrX(_) => self.address(u, h.val),
                Val::U(v) => low.checked_add(v),
                Val::S(v) => u64::try_from(v).ok().and_then(|v| low.checked_add(v)),
                _ => None,
            });
            return Some((low, high));
        }
        // Non-contiguous code (GCC's hot/cold split): the entry is
        // DW_AT_entry_pc when given, else the start of the first range listed
        // (as GDB takes it: GCC lists the entry range first, and the cold
        // part usually lies at a lower address).
        let ra = find(attrs, at::RANGES)?;
        let list = self.ranges(u, ra)?;
        let mut nonempty = list.into_iter().filter(|(a, b)| b > a);
        let entry = find(attrs, at::ENTRY_PC).and_then(|e| match e.val {
            Val::Addr(_) | Val::AddrX(_) => self.address(u, e.val),
            _ => None,
        });
        let first = nonempty.next()?;
        if let Some(e) = entry {
            if let Some((_, hi)) = std::iter::once(first)
                .chain(nonempty)
                .find(|(a, b)| *a <= e && e < *b)
            {
                return Some((e, Some(hi)));
            }
        }
        Some((first.0, Some(first.1)))
    }

    fn ranges(&self, u: &Unit, a: &Attr<'a>) -> Option<Vec<(u64, u64)>> {
        if u.version >= 5 {
            let sec = self.s.rnglists?;
            let off = match a.val {
                Val::SecOff(o) => o,
                Val::U(o) if a.form == form::DATA4 || a.form == form::DATA8 => o,
                Val::RngX(i) => {
                    let base = u.rnglists_base.unwrap_or(if u.dwarf64 { 20 } else { 12 });
                    let os: u64 = if u.dwarf64 { 8 } else { 4 };
                    let at = base.checked_add(i.checked_mul(os)?)?;
                    let mut r = Rd::new(sec, usize::try_from(at).ok()?, self.le);
                    base.checked_add(r.offset(u.dwarf64).ok()?)?
                }
                _ => return None,
            };
            self.rnglist(u, sec, off)
        } else {
            let sec = self.s.ranges?;
            let off = match a.val {
                Val::SecOff(o) | Val::U(o) => o,
                _ => return None,
            };
            let mut r = Rd::new(sec, usize::try_from(off).ok()?, self.le);
            let n = u.addr_size as usize;
            let max = if n >= 8 {
                u64::MAX
            } else {
                (1u64 << (8 * n)) - 1
            };
            let mut base = u.base_addr.unwrap_or(0);
            let mut out = Vec::new();
            for _ in 0..MAX_RANGES {
                let a = r.un(n).ok()?;
                let b = r.un(n).ok()?;
                if a == 0 && b == 0 {
                    break;
                }
                if a == max {
                    base = b;
                    continue;
                }
                out.push((base.wrapping_add(a), base.wrapping_add(b)));
            }
            Some(out)
        }
    }

    fn rnglist(&self, u: &Unit, sec: &'a [u8], off: u64) -> Option<Vec<(u64, u64)>> {
        let mut r = Rd::new(sec, usize::try_from(off).ok()?, self.le);
        let n = u.addr_size as usize;
        let mut base = u.base_addr.unwrap_or(0);
        let mut out = Vec::new();
        for _ in 0..MAX_RANGES {
            let kind = r.u8().ok()?;
            match kind {
                0 => break,
                1 => base = self.addr_index(u, r.uleb().ok()?)?,
                2 => {
                    let a = self.addr_index(u, r.uleb().ok()?)?;
                    let b = self.addr_index(u, r.uleb().ok()?)?;
                    out.push((a, b));
                }
                3 => {
                    let a = self.addr_index(u, r.uleb().ok()?)?;
                    let l = r.uleb().ok()?;
                    out.push((a, a.wrapping_add(l)));
                }
                4 => {
                    let a = r.uleb().ok()?;
                    let b = r.uleb().ok()?;
                    out.push((base.wrapping_add(a), base.wrapping_add(b)));
                }
                5 => base = r.un(n).ok()?,
                6 => {
                    let a = r.un(n).ok()?;
                    let b = r.un(n).ok()?;
                    out.push((a, b));
                }
                7 => {
                    let a = r.un(n).ok()?;
                    let l = r.uleb().ok()?;
                    out.push((a, a.wrapping_add(l)));
                }
                _ => return None,
            }
        }
        Some(out)
    }
}

// ---------------------------------------------------------------------------
// Locations

#[derive(Debug, Clone)]
enum FrameBase {
    Reg(String, i64),
    Cfa,
    Unknown,
}

fn op_name(op: u8) -> String {
    let s = match op {
        0x03 => "DW_OP_addr",
        0x06 => "DW_OP_deref",
        0x08 => "DW_OP_const1u",
        0x09 => "DW_OP_const1s",
        0x0a => "DW_OP_const2u",
        0x0b => "DW_OP_const2s",
        0x0c => "DW_OP_const4u",
        0x0d => "DW_OP_const4s",
        0x0e => "DW_OP_const8u",
        0x0f => "DW_OP_const8s",
        0x10 => "DW_OP_constu",
        0x11 => "DW_OP_consts",
        0x12 => "DW_OP_dup",
        0x23 => "DW_OP_plus_uconst",
        0x30..=0x4f => "DW_OP_lit",
        0x50..=0x6f => "DW_OP_reg",
        0x70..=0x8f => "DW_OP_breg",
        0x90 => "DW_OP_regx",
        0x91 => "DW_OP_fbreg",
        0x92 => "DW_OP_bregx",
        0x93 => "DW_OP_piece",
        0x96 => "DW_OP_nop",
        0x9c => "DW_OP_call_frame_cfa",
        0x9d => "DW_OP_bit_piece",
        0x9e => "DW_OP_implicit_value",
        0x9f => "DW_OP_stack_value",
        0xa0 | 0xf2 => "DW_OP_implicit_pointer",
        0xa1 => "DW_OP_addrx",
        0xa2 => "DW_OP_constx",
        0xa3 | 0xf3 => "DW_OP_entry_value",
        0xe0 => "DW_OP_GNU_push_tls_address",
        0x9b => "DW_OP_form_tls_address",
        0xfb => "DW_OP_GNU_addr_index",
        _ => return format!("DW_OP_0x{op:02x}"),
    };
    s.to_string()
}

fn reg_loc(arch: Arch, n: u64) -> String {
    match u16::try_from(n).ok().and_then(|n| register_name(arch, n)) {
        Some(s) => s.to_string(),
        None => format!("dwarf_reg{n}"),
    }
}

fn frame_base(rd: &Reader, attrs: &[Attr]) -> FrameBase {
    let Some(a) = find(attrs, at::FRAME_BASE) else {
        return FrameBase::Unknown;
    };
    let Val::Block(b) = a.val else {
        return FrameBase::Unknown;
    };
    let mut r = Rd::new(b, 0, rd.le);
    let Ok(o) = r.u8() else {
        return FrameBase::Unknown;
    };
    let fb = match o {
        op::REG0..=op::REG31 => FrameBase::Reg(reg_loc(rd.arch, (o - op::REG0) as u64), 0),
        op::REGX => match r.uleb() {
            Ok(n) => FrameBase::Reg(reg_loc(rd.arch, n), 0),
            Err(_) => FrameBase::Unknown,
        },
        op::BREG0..=op::BREG31 => match r.sleb() {
            Ok(off) => FrameBase::Reg(reg_loc(rd.arch, (o - op::BREG0) as u64), off),
            Err(_) => FrameBase::Unknown,
        },
        op::BREGX => match (r.uleb(), r.sleb()) {
            (Ok(n), Ok(off)) => FrameBase::Reg(reg_loc(rd.arch, n), off),
            _ => FrameBase::Unknown,
        },
        op::CALL_FRAME_CFA => FrameBase::Cfa,
        _ => FrameBase::Unknown,
    };
    if r.at_end() { fb } else { FrameBase::Unknown }
}

fn location(rd: &Reader, u: &Unit, attrs: &[Attr], fb: &FrameBase) -> Location {
    let Some(a) = find(attrs, at::LOCATION) else {
        return Location::None;
    };
    let b = match a.val {
        Val::Block(b) => b,
        Val::SecOff(_) | Val::LocX(_) => {
            return Location::Complex {
                what: "location list".into(),
            };
        }
        Val::U(_) if u.version < 4 && (a.form == form::DATA4 || a.form == form::DATA8) => {
            return Location::Complex {
                what: "location list".into(),
            };
        }
        _ => {
            return Location::Complex {
                what: "unreadable location".into(),
            };
        }
    };
    if b.is_empty() {
        return Location::None;
    }
    let mut r = Rd::new(b, 0, rd.le);
    let Ok(o) = r.u8() else { return Location::None };
    let complex = || Location::Complex {
        what: format!("{} expression", op_name(o)),
    };
    let loc = match o {
        op::REG0..=op::REG31 => Location::Register {
            name: reg_loc(rd.arch, (o - op::REG0) as u64),
        },
        op::REGX => match r.uleb() {
            Ok(n) => Location::Register {
                name: reg_loc(rd.arch, n),
            },
            Err(_) => return complex(),
        },
        op::FBREG => match (r.sleb(), fb) {
            (Ok(off), FrameBase::Reg(reg, add)) => match off.checked_add(*add) {
                Some(offset) => Location::Frame {
                    base: reg.clone(),
                    offset,
                },
                None => return complex(),
            },
            (Ok(off), FrameBase::Cfa) => Location::Frame {
                base: "cfa".into(),
                offset: off,
            },
            (Ok(_), FrameBase::Unknown) => {
                return Location::Complex {
                    what: "DW_OP_fbreg with a complex frame base".into(),
                };
            }
            _ => return complex(),
        },
        op::BREG0..=op::BREG31 => match r.sleb() {
            Ok(offset) => Location::Frame {
                base: reg_loc(rd.arch, (o - op::BREG0) as u64),
                offset,
            },
            Err(_) => return complex(),
        },
        op::BREGX => match (r.uleb(), r.sleb()) {
            (Ok(n), Ok(offset)) => Location::Frame {
                base: reg_loc(rd.arch, n),
                offset,
            },
            _ => return complex(),
        },
        op::ADDR => match r.un(u.addr_size as usize) {
            Ok(address) => Location::Static { address },
            Err(_) => return complex(),
        },
        op::ADDRX | op::GNU_ADDR_INDEX => match r.uleb().ok().and_then(|i| rd.addr_index(u, i)) {
            Some(address) => Location::Static { address },
            None => return complex(),
        },
        _ => return complex(),
    };
    if r.at_end() { loc } else { complex() }
}

/// What the locals of a unit of `producer` share their bytes with. GCC packs
/// the frame where it optimizes or the stack protector is on. A variable
/// nothing takes the address of has bytes of its own even then
/// (`stack_var_conflict_p`), but for a `volatile` one. At `-O0` without the
/// protector that has too, and so has an object of less than 32 bytes
/// (`defer_stack_allocation`), but a function of the unit may be optimized
/// (`__attribute__((optimize))`): the function's code shows whether it has a
/// frame pointer, unless an option gives optimized code one (`-pg` too). The
/// protector may be on and not recorded: by `-fhardened`, or where GCC was
/// configured so. A producer without options (`-gno-record-gcc-switches`) and
/// that of link-time code (`GNU GIMPLE`) do not say how they were compiled.
fn sharing(producer: &[u8]) -> Sharing {
    let last = |starts: &[&str]| {
        let mut words = producer.rsplit(|&byte| byte == b' ');
        words.find(|word| {
            starts
                .iter()
                .any(|start| word.starts_with(start.as_bytes()))
        })
    };
    let known = producer.starts_with(b"GNU C") && last(&["-"]).is_some();
    if !known || last(&["-O"]).is_some_and(|level| level != b"-O0") || last(&["-flto"]).is_some() {
        return Sharing::Blocks;
    }
    let off = last(&["-fstack-protector", "-fno-stack-protector"]) == Some(b"-fno-stack-protector");
    let other = [
        "-fhardened",
        "-fsanitize",
        "-fno-omit-frame-pointer",
        "-mno-omit",
        "-p",
    ];
    match off && last(&other).is_none() {
        true => Sharing::Unoptimized,
        false => Sharing::Objects,
    }
}

/// Where the pieces of a variable are in the frame: the start of the piece
/// and its bytes, `None` for all of the variable.
type FramePieces = Vec<(Location, Option<u64>)>;

/// The bytes of the frame a variable holds anywhere in the function, by its
/// location or by any entry of its location list. `None` where one of them
/// cannot be read or may be anywhere.
fn frame_pieces(rd: &Reader, u: &Unit, attrs: &[Attr], fb: &FrameBase) -> Option<FramePieces> {
    let mut pieces = Vec::new();
    let Some(a) = find(attrs, at::LOCATION) else {
        return Some(pieces);
    };
    match a.val {
        Val::Block(expression) => expression_pieces(rd, u, expression, fb, &mut pieces)?,
        Val::SecOff(at) => list_pieces(rd, u, at, fb, &mut pieces)?,
        Val::U(at) if u.version < 4 && (a.form == form::DATA4 || a.form == form::DATA8) => {
            list_pieces(rd, u, at, fb, &mut pieces)?;
        }
        Val::LocX(index) => {
            let base = u.loclists_base?;
            let bytes = if u.dwarf64 { 8 } else { 4 };
            let at = usize::try_from(base.checked_add(index.checked_mul(bytes)?)?).ok()?;
            let at = Rd::new(rd.s.loclists?, at, rd.le).offset(u.dwarf64).ok()?;
            list_pieces(rd, u, base.checked_add(at)?, fb, &mut pieces)?;
        }
        _ => return None,
    }
    Some(pieces)
}

/// [`frame_pieces`] of every entry of the location list at `at`. `None` too
/// once the file's lists are read as often as [`list_budget`] allows.
fn list_pieces(
    rd: &Reader,
    u: &Unit,
    at: u64,
    fb: &FrameBase,
    pieces: &mut FramePieces,
) -> Option<()> {
    let at = usize::try_from(at).ok()?;
    let address = u.addr_size as usize;
    let new = u.version >= 5;
    let mut r = Rd::new(if new { rd.s.loclists? } else { rd.s.loc? }, at, rd.le);
    let mut read = r.pos;
    for _ in 0..MAX_RANGES {
        let left = rd.list_bytes.get().checked_sub(r.pos - read)?;
        rd.list_bytes.set(left);
        read = r.pos;
        let length = if new {
            match r.u8().ok()? {
                0 => return Some(()),
                1 => {
                    r.uleb().ok()?;
                    continue;
                }
                // Two of `startx`, `length` and `offset`, or GNU's views.
                kind @ (2 | 3 | 4 | 9) => {
                    r.uleb().ok()?;
                    r.uleb().ok()?;
                    if kind == 9 {
                        continue;
                    }
                }
                5 => {}
                6 => {
                    r.un(address).ok()?;
                    continue;
                }
                7 => {
                    r.un(address).ok()?;
                    r.un(address).ok()?;
                }
                8 => {
                    r.un(address).ok()?;
                    r.uleb().ok()?;
                }
                _ => return None,
            }
            r.uleb().ok()?
        } else {
            let (from, to) = (r.un(address).ok()?, r.un(address).ok()?);
            if (from, to) == (0, 0) {
                return Some(());
            }
            // A new base address.
            if from == u64::MAX >> (64 - 8 * address.clamp(1, 8)) {
                continue;
            }
            r.un(2).ok()?
        };
        let expression = r.take(usize::try_from(length).ok()?).ok()?;
        expression_pieces(rd, u, expression, fb, pieces)?;
    }
    None
}

/// [`frame_pieces`] of one expression.
fn expression_pieces(
    rd: &Reader,
    u: &Unit,
    expression: &[u8],
    fb: &FrameBase,
    pieces: &mut FramePieces,
) -> Option<()> {
    let mut r = Rd::new(expression, 0, rd.le);
    // Of the piece being read: its place in the frame, whether it depends on
    // a register, and whether it is a value and no place.
    let mut place: Option<(String, i64)> = None;
    let (mut register, mut value, mut plain) = (false, false, true);
    let mut end =
        |place: &mut Option<(String, i64)>, plain: bool, register: bool, value: bool, bytes| {
            match place.take() {
                _ if value || !register => {}
                Some((base, offset)) if plain => {
                    let place = (Location::Frame { base, offset }, bytes);
                    if !pieces.contains(&place) {
                        if pieces.len() == MAX_FRAME_PIECES {
                            return None;
                        }
                        pieces.push(place);
                    }
                }
                _ => return None,
            }
            Some(())
        };
    while !r.at_end() {
        let o = r.u8().ok()?;
        let first = place.is_none() && !register;
        let mut stands = |base: Option<(String, i64)>| {
            register = true;
            plain &= first;
            place = base;
        };
        match o {
            op::REG0..=op::REG31 => {}
            op::REGX => _ = r.uleb().ok()?,
            op::BREG0..=op::BREG31 | op::BREGX => {
                let number = match o {
                    op::BREGX => r.uleb().ok()?,
                    _ => u64::from(o - op::BREG0),
                };
                let (base, offset) = (reg_loc(rd.arch, number), r.sleb().ok()?);
                // Another register is a pointer: a variable the compiler
                // finds through one has no bytes of its own in the frame.
                if ["rsp", "rbp", "esp", "ebp", "sp", "x29"].contains(&base.as_str()) {
                    stands(Some((base, offset)));
                }
            }
            op::FBREG => {
                let offset = r.sleb().ok()?;
                stands(match fb {
                    FrameBase::Reg(base, add) => Some((base.clone(), offset.checked_add(*add)?)),
                    FrameBase::Cfa => Some(("cfa".into(), offset)),
                    FrameBase::Unknown => None,
                });
            }
            op::CALL_FRAME_CFA => stands(Some(("cfa".into(), 0))),
            op::PLUS_UCONST => {
                let add = i64::try_from(r.uleb().ok()?).ok();
                place = place.and_then(|(base, at)| Some((base, at.checked_add(add?)?)));
            }
            op::PIECE => {
                let bytes = r.uleb().ok()?;
                end(&mut place, plain, register, value, Some(bytes))?;
                (register, value, plain) = (false, false, true);
            }
            // Through a pointer, as from another register.
            op::DEREF => {
                (register, plain) = (false, true);
                place = None;
            }
            op::STACK_VALUE => value = true,
            op::IMPLICIT_VALUE => {
                let bytes = usize::try_from(r.uleb().ok()?).ok()?;
                r.take(bytes).ok()?;
                value = true;
            }
            op::IMPLICIT_POINTER | op::GNU_IMPLICIT_POINTER => {
                r.offset(u.dwarf64).ok()?;
                r.sleb().ok()?;
                value = true;
            }
            // What a register held at entry: no address of this frame.
            op::ENTRY_VALUE | op::GNU_ENTRY_VALUE => {
                let bytes = usize::try_from(r.uleb().ok()?).ok()?;
                r.take(bytes).ok()?;
            }
            op::NOP | op::GNU_UNINIT => {}
            // Any other operation: the result is no place this can tell.
            _ => {
                plain = false;
                match o {
                    op::ADDR => _ = r.un(u.addr_size as usize).ok()?,
                    0x08 | 0x09 | 0x15 | 0x94 | 0x95 => _ = r.u8().ok()?,
                    0x0a | 0x0b | 0x28 | 0x2f => _ = r.un(2).ok()?,
                    0x0c | 0x0d => _ = r.un(4).ok()?,
                    0x0e | 0x0f => _ = r.un(8).ok()?,
                    0x11 => _ = r.sleb().ok()?,
                    0x10 | op::ADDRX | 0xa2 | 0xa8 | 0xa9 => _ = r.uleb().ok()?,
                    // A value of a caller's parameter: its entry.
                    0xfa => _ = r.un(4).ok()?,
                    op::GNU_ADDR_INDEX | 0xfc | 0xf7 | 0xf9 => _ = r.uleb().ok()?,
                    // A typed constant, register or load.
                    0xa4 | 0xf4 => {
                        r.uleb().ok()?;
                        let bytes = r.u8().ok()?;
                        r.take(usize::from(bytes)).ok()?;
                    }
                    0xa5 | 0xf5 => {
                        r.uleb().ok()?;
                        r.uleb().ok()?;
                        (register, place) = (true, None);
                    }
                    0xa6 | 0xf6 => {
                        r.u8().ok()?;
                        r.uleb().ok()?;
                    }
                    0x12..=0x14 | 0x16..=0x22 | 0x24..=0x27 | 0x29..=0x2e | 0x30..=0x4f => {}
                    0x9b | 0xe0 => {}
                    _ => return None,
                }
            }
        }
    }
    end(&mut place, plain, register, value, None)
}

/// An address a linker writes in place of code or data it removed or folded
/// away (ld.lld --gc-sections and --icf: 0; the -1 and -2 of other linkers
/// and of lld's own options), which no image places code or a variable at:
/// such an entry has no address. 0 is kept here where the image has symbols
/// at 0 ([`Sections::at_zero`]); [`Ctx::keep_named_at_zero`] decides.
fn tombstone(u: &Unit, zero_possible: bool, address: u64) -> bool {
    let max = if u.addr_size >= 8 {
        u64::MAX
    } else {
        (1u64 << (8 * u.addr_size as u32)) - 1
    };
    (address == 0 && !zero_possible) || address == max || address == max - 1
}

// ---------------------------------------------------------------------------
// Raw items of one unit

struct RawVar {
    name: Option<String>,
    ty: Option<RefOrSig>,
    origin: Option<DieRef>,
    loc: Location,
}

struct RawFunc {
    name: Option<String>,
    linkage: Option<String>,
    chain: Option<DieRef>,
    ret: Option<RefOrSig>,
    low: u64,
    high: Option<u64>,
    external: bool,
    cc: Option<String>,
    variadic: bool,
    params: Vec<RawVar>,
    locals: Vec<RawVar>,
    /// Other variables with bytes of the frame, and whether one may be
    /// missing ([`Held`]).
    held: Vec<(RawVar, FramePieces)>,
    held_lost: bool,
    inner: Vec<usize>,
    /// A variable has a location list, or a call an entry: the function is
    /// optimized, whatever its unit is.
    optimized: bool,
    frame_base: FrameBase,
    vars_cut: bool,
    /// A concrete instance of an abstract origin, or artificial.
    clone: bool,
}

enum Bits {
    None,
    /// DWARF 4+: bit offset from the start of the containing entity.
    DataBit {
        offset: u64,
        size: u32,
    },
    /// DWARF 2/3: byte offset of the storage unit, its size and the bit
    /// offset counted from its most significant bit.
    Old {
        unit: u64,
        byte_size: Option<u64>,
        bit_offset: i64,
        size: u32,
    },
}

struct RawField {
    name: String,
    ty: Option<RefOrSig>,
    offset: u64,
    bits: Bits,
}

struct RawDef {
    /// The definition's DIE, and the declaration it completes.
    die: DieRef,
    spec: Option<DieRef>,
    kind: DefKind,
    name: String,
    anonymous: bool,
    size: Option<u64>,
    align: Option<u32>,
    decl: bool,
    fields: Vec<RawField>,
    enumerators: Vec<(String, Attr<'static>)>,
    target: Option<RefOrSig>,
    cut: bool,
    /// The linkage name of the first member function it declares.
    member_linkage: Option<String>,
    /// It declares a member function.
    member_functions: bool,
    /// `DW_AT_calling_convention`: by reference (true) or by value.
    pass_by_reference: Option<bool>,
    virtuals: Vec<RawVirtual>,
}

/// A virtual function a type declares, with its place in the table.
struct RawVirtual {
    index: u64,
    name: String,
    ret: Option<RefOrSig>,
    params: Vec<(String, Option<RefOrSig>)>,
    variadic: bool,
}

struct RawGlobal {
    name: Option<String>,
    linkage: Option<String>,
    chain: Option<DieRef>,
    ty: Option<RefOrSig>,
    address: u64,
    external: bool,
}

#[derive(Clone, Copy)]
struct Frame {
    restore: usize,
    /// The prefix was replaced by its cut form ([`Ctx::push_prefix`]): the
    /// one before is on `Ctx::saved_prefixes`.
    saved: bool,
    func: Option<usize>,
    /// Inside a function inlined into this one.
    inlined: Option<usize>,
    direct: bool,
    def: Option<usize>,
    top: bool,
    /// Inside a function, with code of its own or not.
    routine: bool,
    /// The last of [`RawDef::virtuals`] of this type is the parent.
    method: Option<usize>,
}

fn kind_word(kind: DefKind) -> &'static str {
    match kind {
        DefKind::Struct => "struct",
        DefKind::Union => "union",
        DefKind::Enum => "enum",
        DefKind::Typedef => "typedef",
    }
}

fn anon_name(kind: DefKind, d: DieRef) -> String {
    if d.sect == SECT_TYPES {
        format!("__anon_{}_t{:x}", kind_word(kind), d.off)
    } else {
        format!("__anon_{}_{:x}", kind_word(kind), d.off)
    }
}

fn def_kind(t: u16) -> Option<DefKind> {
    match t {
        tag::STRUCTURE_TYPE | tag::CLASS_TYPE => Some(DefKind::Struct),
        tag::UNION_TYPE => Some(DefKind::Union),
        tag::ENUMERATION_TYPE => Some(DefKind::Enum),
        tag::TYPEDEF => Some(DefKind::Typedef),
        _ => None,
    }
}

fn calling_convention(v: u64) -> Option<String> {
    let s = match v {
        1 => return None,
        2 => "program",
        3 => "nocall",
        4 => "pass_by_reference",
        5 => "pass_by_value",
        0x40 => "renesas_sh",
        0x41 => "fastcall",
        0xb0 => "safecall",
        0xb1 => "stdcall",
        0xb2 => "pascal",
        0xb3 => "fastcall",
        0xb4 => "msreturn",
        0xb5 => "thiscall",
        0xb6 => "fastcall",
        0xc0 => "vectorcall",
        0xc1 => "win64",
        0xc2 => "sysv",
        0xc3 => "aapcs",
        0xc4 => "aapcs_vfp",
        0xc5 => "intel_ocl_bicc",
        0xc6 => "spir_function",
        0xc7 => "opencl_kernel",
        0xc8 => "swift",
        0xc9 => "preserve_most",
        0xca => "preserve_all",
        0xcb => "regcall",
        _ => return Some(format!("dw_cc_0x{v:x}")),
    };
    Some(s.to_string())
}

// ---------------------------------------------------------------------------
// The reader state

struct Ctx<'a, 'l> {
    rd: Reader<'a>,
    limits: &'l DebugLimits,
    out: DebugInfo,
    records: usize,
    stop: bool,
    /// Qualified names of DIEs inside namespaces and classes.
    scope_names: HashMap<DieRef, String>,
    /// The same for type units (kept for the whole read).
    scope_names_types: HashMap<DieRef, String>,
    /// Resolved types by DIE, with their node counts.
    memo: HashMap<DieRef, (Ty, usize, Vec<NameRef>)>,
    ty_nodes: usize,
    unit_ty_budget: usize,
    unit_ty_cut: bool,
    visiting: Vec<DieRef>,
    cuts: usize,
    prefix: String,
    /// Prefixes replaced by their cut form, innermost last.
    saved_prefixes: Vec<String>,
    // per unit raw items
    funcs: Vec<RawFunc>,
    defs: Vec<RawDef>,
    /// Member function declarations by DIE: the definition they are in.
    member_decls: HashMap<DieRef, usize>,
    /// Out-of-line abstract instances by DIE: the declaration they
    /// specify.
    member_specs: HashMap<DieRef, DieRef>,
    globals: Vec<RawGlobal>,
    // merging
    def_index: HashMap<(DefKind, String), Vec<usize>>,
    anon_index: HashMap<String, String>,
    seen_funcs: HashMap<(u64, String), ()>,
    seen_globals: HashMap<(u64, String), ()>,
    /// The basename of the current compile unit's `DW_AT_name`.
    unit_file: Option<String>,
    /// The current unit states a type somewhere, or was not read whole.
    unit_typed: bool,
    unit_sharing: Sharing,
    /// Entries at address 0 per symbol at 0 (its index in
    /// [`Sections::at_zero`]), also the copies `seen_funcs` and
    /// `seen_globals` leave out.
    zero_claims: HashMap<usize, usize>,
    /// The symbol at 0 of each stored entry at 0, by kind and name.
    zero_pick: HashMap<(bool, String), usize>,
    items_full: bool,
    /// The named definitions of the unit being resolved, by DIE (and by
    /// the declaration a definition completes): their index in `defs`.
    unit_defs: HashMap<DieRef, usize>,
    /// Names two or more definitions of the unit being resolved share
    /// (GCC names `T<64>` and `T<64u>` both `T<64>`).
    unit_dup: HashSet<NameRef>,
    /// Names the unit being resolved defines (not anonymously).
    unit_names: HashSet<NameRef>,
    /// Names the type expressions read since a mark refer to by a DIE that
    /// is no definition of the unit (a declaration, another unit's type).
    decl_hits: Vec<NameRef>,
    /// The same per stored type, function and global, in their order.
    type_hits: Vec<Vec<NameRef>>,
    func_hits: Vec<Vec<NameRef>>,
    global_hits: Vec<Vec<NameRef>>,
}

/// A struct, union, enum or typedef by kind and name.
type NameRef = (DefKind, String);

/// Marks the name of a definition two of a unit share until its stored
/// name is known: `name`, the marker and the definition's index.
const UNIT_NAME_MARK: char = '\u{1}';

/// Ends a name the unit defines where a reference names it by another DIE
/// (a declaration, which may mean another type GCC names alike): it is
/// that definition only if the definition is stored under the name
/// ([`resolve_declared`]).
const DECL_NAME_MARK: char = '\u{2}';

/// Read DWARF debug information.
pub fn read(
    sections: &Sections,
    little_endian: bool,
    arch: Arch,
    limits: &DebugLimits,
) -> DebugInfo {
    let mut out = DebugInfo {
        format: "dwarf",
        ..Default::default()
    };
    let max = limits.max_section_bytes;
    let mut s = *sections;
    let cut = |name: &str, v: &mut Option<&[u8]>, out: &mut DebugInfo| {
        if let Some(b) = *v {
            if b.len() > max {
                *v = Some(&b[..max]);
                out.truncated = true;
                out.problem(format!(
                    "{name} is larger than the section bound ({max} bytes); only its start was read"
                ));
            }
        }
    };
    cut(".debug_info", &mut s.info, &mut out);
    cut(".debug_abbrev", &mut s.abbrev, &mut out);
    cut(".debug_str", &mut s.str, &mut out);
    cut(".debug_line_str", &mut s.line_str, &mut out);
    cut(".debug_str_offsets", &mut s.str_offsets, &mut out);
    cut(".debug_addr", &mut s.addr, &mut out);
    cut(".debug_ranges", &mut s.ranges, &mut out);
    cut(".debug_rnglists", &mut s.rnglists, &mut out);
    cut(".debug_types", &mut s.types, &mut out);
    cut(".debug_loc", &mut s.loc, &mut out);
    cut(".debug_loclists", &mut s.loclists, &mut out);

    if s.info.is_none() && s.types.is_none() {
        out.problem("no .debug_info section");
        return out;
    }
    if s.abbrev.is_none() {
        out.problem("no .debug_abbrev section");
        return out;
    }
    let list_bytes = Cell::new(list_budget(&s));
    let rd = Reader {
        s,
        le: little_endian,
        arch,
        units: Vec::new(),
        by_sect: [Vec::new(), Vec::new()],
        tables: Vec::new(),
        sigs: HashMap::new(),
        names_cut: RefCell::new(HashSet::new()),
        list_bytes,
    };
    let mut cx = Ctx {
        rd,
        limits,
        out,
        records: 0,
        stop: false,
        scope_names: HashMap::new(),
        scope_names_types: HashMap::new(),
        memo: HashMap::new(),
        ty_nodes: 0,
        unit_ty_budget: 0,
        unit_ty_cut: false,
        visiting: Vec::new(),
        cuts: 0,
        prefix: String::new(),
        saved_prefixes: Vec::new(),
        funcs: Vec::new(),
        defs: Vec::new(),
        globals: Vec::new(),
        member_decls: HashMap::new(),
        member_specs: HashMap::new(),
        def_index: HashMap::new(),
        anon_index: HashMap::new(),
        seen_funcs: HashMap::new(),
        seen_globals: HashMap::new(),
        unit_file: None,
        unit_typed: false,
        unit_sharing: Sharing::Blocks,
        zero_claims: HashMap::new(),
        zero_pick: HashMap::new(),
        items_full: false,
        unit_defs: HashMap::new(),
        unit_dup: HashSet::new(),
        unit_names: HashSet::new(),
        decl_hits: Vec::new(),
        type_hits: Vec::new(),
        func_hits: Vec::new(),
        global_hits: Vec::new(),
    };
    cx.read_headers(SECT_TYPES);
    cx.read_headers(SECT_INFO);
    cx.read_roots();
    // Type units first, so that their scope names are known when compile
    // units refer to them by signature.
    let order: Vec<usize> = {
        let mut t: Vec<usize> = Vec::new();
        let mut c: Vec<usize> = Vec::new();
        for (i, u) in cx.rd.units.iter().enumerate() {
            if !u.ok {
                continue;
            }
            if u.shared() { t.push(i) } else { c.push(i) }
        }
        t.extend(c);
        t
    };
    // A first walk over the type and partial units only learns their names:
    // one such unit refers to another's types.
    for &ui in &order {
        if cx.stop || !cx.rd.units[ui].shared() {
            break;
        }
        let u = cx.rd.units[ui];
        cx.prefix.clear();
        let _ = cx.walk(&u);
        cx.funcs.clear();
        cx.defs.clear();
        cx.globals.clear();
    }
    for ui in order {
        if cx.stop {
            break;
        }
        cx.unit(ui);
    }
    cx.keep_named_at_zero();
    cx.leave_out_ambiguous();
    cx.out.names_cut = cx.rd.names_cut.borrow().len();
    cx.out.names_cut_problem();
    cx.out
}

impl<'a, 'l> Ctx<'a, 'l> {
    fn sect_name(s: u8) -> &'static str {
        if s == SECT_INFO {
            ".debug_info"
        } else {
            ".debug_types"
        }
    }

    fn unit_problem(&mut self, sect: u8, off: u64, why: &str) {
        self.out.problem(format!(
            "unit at 0x{off:x} in {}: {why}",
            Self::sect_name(sect)
        ));
    }

    fn read_headers(&mut self, sect: u8) {
        let buf = self.rd.sect(sect);
        let mut pos = 0usize;
        let mut abbrev_cache: HashMap<u64, Option<usize>> = HashMap::new();
        while pos < buf.len() {
            if self.rd.units.len() >= self.limits.max_records {
                self.out.truncated = true;
                self.out.problem("too many units");
                break;
            }
            let start = pos;
            let mut r = Rd::new(buf, pos, self.rd.le);
            let Ok(len32) = r.u32() else {
                self.out.truncated = true;
                self.unit_problem(sect, start as u64, "truncated unit length");
                break;
            };
            let (dwarf64, len) = if len32 == 0xffff_ffff {
                match r.u64() {
                    Ok(l) => (true, l),
                    Err(_) => {
                        self.out.truncated = true;
                        self.unit_problem(sect, start as u64, "truncated unit length");
                        break;
                    }
                }
            } else if len32 >= 0xffff_fff0 {
                self.out.truncated = true;
                self.out.units_failed += 1;
                self.unit_problem(sect, start as u64, "reserved unit length");
                break;
            } else {
                (false, len32 as u64)
            };
            let end = match usize::try_from(len).ok().and_then(|l| r.pos.checked_add(l)) {
                Some(e) if e <= buf.len() => e,
                _ => {
                    self.out.truncated = true;
                    self.out.units_failed += 1;
                    self.unit_problem(
                        sect,
                        start as u64,
                        "unit length past the end of the section",
                    );
                    break;
                }
            };
            pos = end;
            if len == 0 {
                continue;
            }
            let mut u = Unit {
                sect,
                off: start as u64,
                end,
                die_start: end,
                version: 0,
                unit_type: UT_COMPILE,
                addr_size: 8,
                dwarf64,
                abbrev: usize::MAX,
                str_offsets_base: None,
                addr_base: None,
                rnglists_base: None,
                loclists_base: None,
                base_addr: None,
                type_die: None,
                signature: None,
                ok: false,
            };
            let mut hr = Rd::new(&buf[..end], r.pos, self.rd.le);
            let res: R<u64> = (|| {
                u.version = hr.u16()?;
                if !(2..=5).contains(&u.version) {
                    return Err("unsupported DWARF version");
                }
                let abbrev_off;
                if u.version >= 5 {
                    u.unit_type = hr.u8()?;
                    u.addr_size = hr.u8()?;
                    abbrev_off = hr.offset(dwarf64)?;
                    match u.unit_type {
                        UT_COMPILE | UT_PARTIAL => {}
                        UT_TYPE | UT_SPLIT_TYPE => {
                            u.signature = Some(hr.u64()?);
                            let to = hr.offset(dwarf64)?;
                            u.type_die = Some(u.off.checked_add(to).ok_or("type offset overflow")?);
                        }
                        UT_SKELETON | UT_SPLIT_COMPILE => {
                            hr.u64()?;
                        }
                        _ => return Err("unknown unit type"),
                    }
                } else {
                    abbrev_off = hr.offset(dwarf64)?;
                    u.addr_size = hr.u8()?;
                    if sect == SECT_TYPES {
                        u.unit_type = UT_TYPE;
                        u.signature = Some(hr.u64()?);
                        let to = hr.offset(dwarf64)?;
                        u.type_die = Some(u.off.checked_add(to).ok_or("type offset overflow")?);
                    }
                }
                if !matches!(u.addr_size, 1 | 2 | 4 | 8) {
                    return Err("bad address size");
                }
                Ok(abbrev_off)
            })();
            let abbrev_off = match res {
                Ok(a) => a,
                Err(e) => {
                    self.out.units_failed += 1;
                    self.unit_problem(sect, start as u64, e);
                    continue;
                }
            };
            u.die_start = hr.pos;
            if self.rd.units.len() > 0 || true {
                if u.version > self.out.version as u16 {
                    self.out.version = u.version as u32;
                }
            }
            if matches!(u.unit_type, UT_SKELETON | UT_SPLIT_COMPILE | UT_SPLIT_TYPE) {
                self.out.units += 1;
                self.unit_problem(
                    sect,
                    u.off,
                    "split DWARF unit: its content (in a .dwo file) is not read",
                );
                continue;
            }
            let ti = match abbrev_cache.get(&abbrev_off) {
                Some(t) => *t,
                None => {
                    let t = match AbbrevTable::parse(
                        self.rd.s.abbrev.unwrap_or(&[]),
                        abbrev_off,
                        self.rd.le,
                    ) {
                        Ok(t) => {
                            self.rd.tables.push(t);
                            Some(self.rd.tables.len() - 1)
                        }
                        Err(e) => {
                            self.unit_problem(
                                sect,
                                u.off,
                                &format!("abbreviation table at 0x{abbrev_off:x}: {e}"),
                            );
                            None
                        }
                    };
                    abbrev_cache.insert(abbrev_off, t);
                    t
                }
            };
            let Some(ti) = ti else {
                self.out.units_failed += 1;
                continue;
            };
            u.abbrev = ti;
            u.ok = true;
            if let (Some(sig), Some(td)) = (u.signature, u.type_die) {
                if self.rd.sigs.len() < MAX_SIGNATURES {
                    self.rd.sigs.entry(sig).or_insert(DieRef { sect, off: td });
                }
            }
            self.rd.by_sect[sect as usize].push(self.rd.units.len());
            self.rd.units.push(u);
        }
    }

    /// Read each unit's root DIE for the bases used to resolve indexed
    /// strings, addresses and ranges.
    fn read_roots(&mut self) {
        let mut attrs = Vec::new();
        for i in 0..self.rd.units.len() {
            let u = self.rd.units[i];
            if !u.ok {
                continue;
            }
            let (h, _) = match self.rd.parse_die(&u, u.die_start, &mut attrs) {
                Ok(x) => x,
                Err(e) => {
                    self.rd.units[i].ok = false;
                    self.out.units_failed += 1;
                    self.unit_problem(u.sect, u.off, &format!("root DIE: {e}"));
                    continue;
                }
            };
            let Some((root_tag, _)) = h else {
                // An empty unit.
                continue;
            };
            let get_off = |n: u16| {
                find(&attrs, n).and_then(|a| match a.val {
                    Val::SecOff(v) | Val::U(v) => Some(v),
                    _ => None,
                })
            };
            let mut m = u;
            if root_tag == tag::PARTIAL_UNIT {
                m.unit_type = UT_PARTIAL;
            }
            m.str_offsets_base = get_off(at::STR_OFFSETS_BASE);
            m.addr_base = get_off(at::ADDR_BASE).or_else(|| get_off(at::GNU_ADDR_BASE));
            m.rnglists_base = get_off(at::RNGLISTS_BASE).or_else(|| get_off(at::GNU_RANGES_BASE));
            m.loclists_base = get_off(at::LOCLISTS_BASE);
            if let Some(lo) = find(&attrs, at::LOW_PC) {
                m.base_addr = self.rd.address(&m, lo.val);
            }
            self.rd.units[i] = m;
        }
    }

    fn unit(&mut self, ui: usize) {
        let u = self.rd.units[ui];
        self.funcs.clear();
        self.defs.clear();
        self.globals.clear();
        self.member_decls.clear();
        self.member_specs.clear();
        self.scope_names.clear();
        self.memo.clear();
        self.unit_ty_budget = (u.end - u.die_start)
            .saturating_mul(16)
            .saturating_add(1 << 16);
        self.unit_ty_cut = false;
        self.prefix.clear();
        self.saved_prefixes.clear();
        self.out.units += 1;
        self.unit_file = None;
        self.unit_typed = false;
        self.unit_sharing = Sharing::Blocks;
        if let Err(e) = self.walk(&u) {
            // The variables after the error were not seen.
            if let Some(f) = self.funcs.last_mut() {
                f.held_lost = true;
            }
            self.unit_typed = true;
            self.out.units_failed += 1;
            self.unit_problem(u.sect, u.off, &format!("{e}; the DIEs before it were kept"));
        }
        self.resolve_unit(&u);
    }

    fn walk(&mut self, u: &Unit) -> Result<(), String> {
        let mut pos = u.die_start;
        let mut stack: Vec<Frame> = Vec::new();
        let mut attrs: Vec<Attr<'a>> = Vec::new();
        let root_frame = Frame {
            restore: 0,
            saved: false,
            func: None,
            inlined: None,
            direct: false,
            def: None,
            top: true,
            routine: false,
            method: None,
        };
        let mut first = true;
        while pos < u.end {
            if self.defs.len() + self.funcs.len() + self.globals.len()
                >= max_unit_items(&self.limits)
            {
                self.out.truncated = true;
                self.unit_problem(
                    u.sect,
                    u.off,
                    &format!(
                        "more than {} definitions, functions and globals in one unit; the \
                         rest of the unit was not read",
                        max_unit_items(&self.limits)
                    ),
                );
                self.unit_typed = true;
                return Ok(());
            }
            self.records += 1;
            if self.records > self.limits.max_records {
                if !self.stop {
                    self.out.truncated = true;
                    self.out.problem(format!(
                        "DIE bound ({}) reached; the rest was not read",
                        self.limits.max_records
                    ));
                }
                self.stop = true;
                self.unit_typed = true;
                return Ok(());
            }
            let here = pos;
            let (h, next) = self
                .rd
                .parse_die(u, pos, &mut attrs)
                .map_err(|e| format!("DIE at 0x{here:x}: {e}"))?;
            if next <= pos {
                return Err(format!("DIE at 0x{here:x}: no progress"));
            }
            pos = next;
            let Some((tg, children)) = h else {
                if let Some(f) = stack.pop() {
                    self.leave(&f);
                    if stack.is_empty() {
                        // The root's children are done.
                        return Ok(());
                    }
                }
                continue;
            };
            let parent = stack.last().copied().unwrap_or(root_frame);
            let d = DieRef {
                sect: u.sect,
                off: here as u64,
            };
            if first {
                first = false;
                if find(&attrs, at::DWO_NAME).is_some() || find(&attrs, at::GNU_DWO_NAME).is_some()
                {
                    self.unit_problem(
                        u.sect,
                        u.off,
                        "split DWARF skeleton: its content (in a .dwo file) is not read",
                    );
                }
            }
            self.unit_typed |= states_type(tg, &attrs);
            let frame = self.die(u, d, tg, &attrs, parent);
            if children {
                if stack.len() >= MAX_NESTING {
                    return Err(format!(
                        "DIE at 0x{here:x}: nesting deeper than {MAX_NESTING}"
                    ));
                }
                stack.push(frame);
            } else {
                self.leave(&frame);
                if stack.is_empty() {
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    fn qualified(&self, own: &str) -> String {
        let mut s = String::with_capacity(self.prefix.len() + own.len());
        s.push_str(&self.prefix);
        s.push_str(own);
        if let Some(hash) = cut_debug_name(&mut s) {
            self.rd.names_cut.borrow_mut().insert(hash);
        }
        s
    }

    fn note_scope(&mut self, d: DieRef, u: &Unit, qualified: &str) {
        if self.prefix.is_empty() {
            return;
        }
        self.note_scope_always(d, u, qualified);
    }

    fn note_scope_always(&mut self, d: DieRef, u: &Unit, qualified: &str) {
        if u.shared() {
            self.scope_names_types.insert(d, qualified.to_string());
        } else {
            self.scope_names.insert(d, qualified.to_string());
        }
    }

    /// Adds a scope to the prefix for `frame`'s children. A prefix longer
    /// than [`MAX_PREFIX_BYTES`] is replaced by its cut form, which ends in
    /// the hash of all of it, so two long scopes stay two scopes;
    /// [`Ctx::qualified`] cuts the name it makes with the hash of all of
    /// that.
    fn push_prefix(&mut self, frame: &mut Frame, part: &str) {
        let before = self.prefix.len();
        self.prefix.push_str(part);
        if self.prefix.len() > MAX_PREFIX_BYTES {
            let mut cut = self.prefix.clone();
            cut_debug_name(&mut cut);
            self.prefix.truncate(before);
            self.saved_prefixes
                .push(std::mem::replace(&mut self.prefix, cut));
            frame.saved = true;
        }
        self.prefix.push_str("::");
    }

    /// Restores the prefix `frame` was entered with.
    fn leave(&mut self, frame: &Frame) {
        if frame.saved {
            if let Some(before) = self.saved_prefixes.pop() {
                self.prefix = before;
            }
        } else {
            self.prefix.truncate(frame.restore);
        }
    }

    /// Notes the bytes of the frame of function `fi` the variable with
    /// `attrs` holds there.
    fn hold(&mut self, u: &Unit, attrs: &[Attr<'a>], fi: usize) {
        let f = &mut self.funcs[fi];
        // Many functions are inlined into one.
        let max = self.limits.max_variables_per_function.saturating_mul(16);
        match frame_pieces(&self.rd, u, attrs, &f.frame_base) {
            Some(pieces) if pieces.is_empty() => {}
            Some(pieces) if f.held.len() < max => {
                let var = RawVar {
                    name: self.rd.name(u, attrs, at::NAME),
                    ty: ref_of(attrs, at::TYPE),
                    origin: ref_of(attrs, at::ABSTRACT_ORIGIN).and_then(|r| self.rd.resolve_ref(r)),
                    loc: Location::None,
                };
                f.held.push((var, pieces));
            }
            _ => f.held_lost = true,
        }
    }

    /// Handle one DIE; returns the frame for its children.
    fn die(&mut self, u: &Unit, d: DieRef, tg: u16, attrs: &[Attr<'a>], parent: Frame) -> Frame {
        let restore = self.prefix.len();
        let mut frame = Frame {
            restore,
            saved: false,
            func: None,
            inlined: None,
            direct: false,
            def: None,
            top: false,
            routine: tg == tag::SUBPROGRAM
                || matches!(tg, tag::LEXICAL_BLOCK | tag::INLINED_SUBROUTINE) && parent.routine,
            method: None,
        };
        match tg {
            tag::COMPILE_UNIT | tag::PARTIAL_UNIT | tag::TYPE_UNIT => {
                frame.top = true;
                if tg == tag::COMPILE_UNIT {
                    self.unit_sharing = find(attrs, at::PRODUCER)
                        .and_then(|producer| self.rd.string(u, producer.val))
                        .map_or(Sharing::Blocks, sharing);
                    self.unit_file = self
                        .rd
                        .name(u, attrs, at::NAME)
                        .map(|name| basename(&name).to_owned());
                }
            }
            tag::NAMESPACE => {
                let n = self
                    .rd
                    .name(u, attrs, at::NAME)
                    .unwrap_or_else(|| "(anonymous namespace)".into());
                self.push_prefix(&mut frame, &n);
                frame.top = true;
            }
            tag::STRUCTURE_TYPE
            | tag::CLASS_TYPE
            | tag::UNION_TYPE
            | tag::ENUMERATION_TYPE
            | tag::TYPEDEF => {
                let kind = def_kind(tg).unwrap_or(DefKind::Struct);
                let mut own = self.rd.name(u, attrs, at::NAME);
                if let Some(s) = ref_of(attrs, at::SIGNATURE) {
                    // A declaration standing for a type unit's definition;
                    // it may carry member function declarations.
                    if own.is_none() {
                        own = self
                            .rd
                            .resolve_ref(s)
                            .and_then(|t| self.rd.die_at(t))
                            .and_then(|(tu, td)| self.rd.name(&tu, &td.attrs, at::NAME));
                    }
                    if let Some(n) = &own {
                        let q = self.qualified(n);
                        self.note_scope(d, u, &q);
                        self.push_prefix(&mut frame, n);
                    }
                    return frame;
                }
                // A definition completing a declaration elsewhere (GCC type
                // units put it outside the declaration's namespace).
                let spec_name = ref_of(attrs, at::SPECIFICATION)
                    .and_then(|r| self.rd.resolve_ref(r))
                    .and_then(|s| self.scope_name(s).cloned());
                let (name, anonymous) = match (&spec_name, &own) {
                    (Some(q), _) => (q.clone(), false),
                    (None, Some(n)) => (self.qualified(n), false),
                    (None, None) => (anon_name(kind, d), true),
                };
                if spec_name.is_some() {
                    self.note_scope_always(d, u, &name);
                } else if !anonymous {
                    self.note_scope(d, u, &name);
                }
                let decl = has_flag(attrs, at::DECLARATION);
                let size = find(attrs, at::BYTE_SIZE).and_then(const_u);
                let align = find(attrs, at::ALIGNMENT)
                    .and_then(const_u)
                    .and_then(|a| u32::try_from(a).ok());
                let target = if kind == DefKind::Typedef || kind == DefKind::Enum {
                    ref_of(attrs, at::TYPE)
                } else {
                    None
                };
                if kind == DefKind::Typedef && anonymous {
                    return frame;
                }
                let spec = ref_of(attrs, at::SPECIFICATION).and_then(|r| self.rd.resolve_ref(r));
                self.defs.push(RawDef {
                    die: d,
                    spec,
                    kind,
                    name,
                    anonymous,
                    size: if kind == DefKind::Typedef || decl {
                        None
                    } else {
                        size
                    },
                    align,
                    decl,
                    fields: Vec::new(),
                    enumerators: Vec::new(),
                    target,
                    cut: false,
                    member_linkage: None,
                    member_functions: false,
                    // DW_CC_pass_by_reference (4) or DW_CC_pass_by_value (5).
                    virtuals: Vec::new(),
                    pass_by_reference: match find(attrs, at::CALLING_CONVENTION).and_then(const_u) {
                        Some(4) => Some(true),
                        Some(5) => Some(false),
                        _ => None,
                    },
                });
                if kind != DefKind::Typedef {
                    frame.def = Some(self.defs.len() - 1);
                }
                let rest = spec_name
                    .as_deref()
                    .and_then(|q| q.strip_prefix(self.prefix.as_str()).map(str::to_string));
                if let Some(r) = rest.filter(|r| !r.is_empty()) {
                    self.push_prefix(&mut frame, &r);
                } else if let Some(n) = &own {
                    self.push_prefix(&mut frame, n);
                }
            }
            tag::MEMBER | tag::INHERITANCE => {
                if tg == tag::MEMBER
                    && (has_flag(attrs, at::EXTERNAL) || has_flag(attrs, at::DECLARATION))
                {
                    // A C++ static data member (DWARF 4).
                    if let Some(n) = self.rd.name(u, attrs, at::NAME) {
                        let q = self.qualified(&n);
                        self.note_scope(d, u, &q);
                    }
                    return frame;
                }
                let Some(di) = parent.def else { return frame };
                let offset = match find(attrs, at::DATA_MEMBER_LOCATION) {
                    None => 0,
                    Some(a) => match a.val {
                        Val::U(v) => v,
                        Val::S(v) => v as u64,
                        Val::Block(b) => {
                            let mut r = Rd::new(b, 0, self.rd.le);
                            match r.u8() {
                                Ok(op::PLUS_UCONST) => match r.uleb() {
                                    Ok(v) if r.at_end() => v,
                                    _ => 0,
                                },
                                // Where a virtual base lies is only in the
                                // table of the object.
                                _ if tg == tag::INHERITANCE => return frame,
                                _ => 0,
                            }
                        }
                        _ => 0,
                    },
                };
                let bit_size = find(attrs, at::BIT_SIZE)
                    .and_then(const_u)
                    .and_then(|v| u32::try_from(v).ok());
                let bits = match bit_size {
                    None => Bits::None,
                    Some(size) => {
                        if let Some(dbo) = find(attrs, at::DATA_BIT_OFFSET).and_then(const_u) {
                            Bits::DataBit { offset: dbo, size }
                        } else if let Some(bo) = find(attrs, at::BIT_OFFSET).and_then(const_s_ext) {
                            Bits::Old {
                                unit: offset,
                                byte_size: find(attrs, at::BYTE_SIZE).and_then(const_u),
                                bit_offset: bo,
                                size,
                            }
                        } else {
                            Bits::DataBit {
                                offset: offset.saturating_mul(8),
                                size,
                            }
                        }
                    }
                };
                let name = if tg == tag::INHERITANCE {
                    let def = &self.defs[di];
                    let n = def
                        .fields
                        .iter()
                        .filter(|f| f.name.starts_with("__base_"))
                        .count();
                    format!("__base_{n}")
                } else {
                    self.rd.name(u, attrs, at::NAME).unwrap_or_default()
                };
                let ty = ref_of(attrs, at::TYPE);
                let def = &mut self.defs[di];
                if def.fields.len() >= MAX_MEMBERS {
                    def.cut = true;
                } else {
                    def.fields.push(RawField {
                        name,
                        ty,
                        offset,
                        bits,
                    });
                }
            }
            tag::ENUMERATOR => {
                let Some(di) = parent.def else { return frame };
                let name = self.rd.name(u, attrs, at::NAME).unwrap_or_default();
                let v = find(attrs, at::CONST_VALUE).copied();
                let def = &mut self.defs[di];
                if def.fields.len() + def.enumerators.len() >= MAX_MEMBERS {
                    def.cut = true;
                } else {
                    let a = match v {
                        Some(Attr {
                            name,
                            form,
                            val: Val::U(x),
                        }) => Attr {
                            name,
                            form,
                            val: Val::U(x),
                        },
                        Some(Attr {
                            name,
                            form,
                            val: Val::S(x),
                        }) => Attr {
                            name,
                            form,
                            val: Val::S(x),
                        },
                        _ => Attr {
                            name: 0,
                            form: 0,
                            val: Val::Unavailable,
                        },
                    };
                    def.enumerators.push((name, a));
                }
            }
            tag::SUBPROGRAM => {
                // Any member function the type declares, defined here or
                // not, with or without a linkage name.
                if let Some(di) = parent.def {
                    self.defs[di].member_functions = true;
                }
                let own = self.rd.name(u, attrs, at::NAME);
                let range = self.rd.code_range(u, attrs);
                match range {
                    Some((low, high))
                        if !tombstone(u, !self.rd.s.at_zero.is_empty(), low)
                            && !has_flag(attrs, at::DECLARATION) =>
                    {
                        let name = own.as_ref().map(|n| self.qualified(n));
                        if let Some(n) = &name {
                            self.note_scope(d, u, n);
                        }
                        let linkage = self
                            .rd
                            .name(u, attrs, at::LINKAGE_NAME)
                            .or_else(|| self.rd.name(u, attrs, at::MIPS_LINKAGE_NAME));
                        let chain = match ref_of(attrs, at::SPECIFICATION)
                            .or_else(|| ref_of(attrs, at::ABSTRACT_ORIGIN))
                        {
                            Some(r) => self.rd.resolve_ref(r),
                            None => None,
                        };
                        let cc = find(attrs, at::CALLING_CONVENTION)
                            .and_then(const_u)
                            .and_then(calling_convention);
                        // DW_CC_nocall: the compiler changed how the
                        // function takes its values (clang's dead-argument
                        // elimination keeps the name and drops a parameter).
                        let clone = ref_of(attrs, at::ABSTRACT_ORIGIN).is_some()
                            || has_flag(attrs, at::ARTIFICIAL)
                            || cc.as_deref() == Some("nocall");
                        self.funcs.push(RawFunc {
                            name,
                            linkage,
                            chain,
                            ret: ref_of(attrs, at::TYPE),
                            low,
                            high,
                            external: has_flag(attrs, at::EXTERNAL),
                            cc,
                            variadic: false,
                            params: Vec::new(),
                            locals: Vec::new(),
                            held: Vec::new(),
                            held_lost: false,
                            inner: Vec::new(),
                            optimized: false,
                            frame_base: frame_base(&self.rd, attrs),
                            vars_cut: false,
                            clone,
                        });
                        frame.func = Some(self.funcs.len() - 1);
                        frame.direct = true;
                    }
                    _ => {
                        if let Some(n) = &own {
                            let q = self.qualified(n);
                            self.note_scope(d, u, &q);
                        }
                        // A member function the type declares: its linkage
                        // name spells the type as mangled.
                        if let Some(di) = parent.def {
                            self.member_decls.insert(d, di);
                            let declared = &mut self.defs[di].virtuals;
                            if let Some(index) = find(attrs, at::VTABLE_ELEM_LOCATION)
                                .and_then(table_index)
                                .filter(|_| declared.len() < MAX_VIRTUALS)
                                && let Some(name) = &own
                            {
                                declared.push(RawVirtual {
                                    index,
                                    name: name.clone(),
                                    ret: ref_of(attrs, at::TYPE),
                                    params: Vec::new(),
                                    variadic: false,
                                });
                                frame.method = Some(di);
                            }
                            if self.defs[di].member_linkage.is_none() {
                                self.defs[di].member_linkage = self
                                    .rd
                                    .name(u, attrs, at::LINKAGE_NAME)
                                    .or_else(|| self.rd.name(u, attrs, at::MIPS_LINKAGE_NAME));
                            }
                        } else if let Some(spec) =
                            ref_of(attrs, at::SPECIFICATION).and_then(|r| self.rd.resolve_ref(r))
                        {
                            self.member_specs.insert(d, spec);
                        }
                    }
                }
            }
            tag::LEXICAL_BLOCK => {
                frame.func = parent.func;
                frame.inlined = parent.inlined;
            }
            tag::INLINED_SUBROUTINE => {
                frame.inlined = parent.func.or(parent.inlined);
            }
            tag::CALL_SITE | tag::GNU_CALL_SITE => {
                if let Some(fi) = parent.func.or(parent.inlined) {
                    self.funcs[fi].optimized = true;
                }
            }
            tag::FORMAL_PARAMETER | tag::VARIABLE if parent.inlined.is_some() => {
                if let Some(fi) = parent.inlined {
                    self.hold(u, attrs, fi);
                }
            }
            tag::FORMAL_PARAMETER | tag::VARIABLE => {
                if let Some(fi) = parent.func {
                    if tg == tag::FORMAL_PARAMETER && !parent.direct {
                        return frame;
                    }
                    let fb = self.funcs[fi].frame_base.clone();
                    let loc = location(&self.rd, u, attrs, &fb);
                    if matches!(loc, Location::Complex { .. }) {
                        self.hold(u, attrs, fi);
                    }
                    let origin =
                        ref_of(attrs, at::ABSTRACT_ORIGIN).and_then(|r| self.rd.resolve_ref(r));
                    let v = RawVar {
                        name: self.rd.name(u, attrs, at::NAME),
                        ty: ref_of(attrs, at::TYPE),
                        origin,
                        loc,
                    };
                    // A static local is a variable at a fixed address as any
                    // global is; its name is not of the function's scope.
                    if tg == tag::VARIABLE
                        && let Location::Static { address } = v.loc
                        && !tombstone(u, false, address)
                    {
                        self.globals.push(RawGlobal {
                            name: v.name.clone(),
                            linkage: self
                                .rd
                                .name(u, attrs, at::LINKAGE_NAME)
                                .or_else(|| self.rd.name(u, attrs, at::MIPS_LINKAGE_NAME)),
                            chain: origin.or_else(|| {
                                ref_of(attrs, at::SPECIFICATION)
                                    .and_then(|r| self.rd.resolve_ref(r))
                            }),
                            ty: v.ty,
                            address,
                            external: false,
                        });
                    }
                    let max = self.limits.max_variables_per_function;
                    let f = &mut self.funcs[fi];
                    f.optimized |= find(attrs, at::LOCATION)
                        .is_some_and(|location| !matches!(location.val, Val::Block(_)));
                    if f.params.len() + f.locals.len() >= max {
                        f.vars_cut = true;
                    } else if tg == tag::FORMAL_PARAMETER {
                        f.params.push(v);
                    } else {
                        if !parent.direct {
                            f.inner.push(f.locals.len());
                        }
                        f.locals.push(v);
                    }
                } else if let Some(method) = parent
                    .method
                    .and_then(|di| self.defs[di].virtuals.last_mut())
                    .filter(|_| tg == tag::FORMAL_PARAMETER)
                {
                    // An artificial one without a name is `this`.
                    let name = self.rd.name(u, attrs, at::NAME).unwrap_or_else(|| {
                        let this = method.params.is_empty() && has_flag(attrs, at::ARTIFICIAL);
                        if this { "this" } else { "" }.to_owned()
                    });
                    method.params.push((name, ref_of(attrs, at::TYPE)));
                } else if tg == tag::VARIABLE {
                    let own = self.rd.name(u, attrs, at::NAME);
                    let q = own.as_ref().map(|n| self.qualified(n));
                    if let Some(q) = &q {
                        self.note_scope(d, u, q);
                    }
                    if !(parent.top || parent.routine) || has_flag(attrs, at::DECLARATION) {
                        return frame;
                    }
                    let address = match location(&self.rd, u, attrs, &FrameBase::Unknown) {
                        Location::Static { address }
                            if !tombstone(u, !self.rd.s.at_zero.is_empty(), address) =>
                        {
                            address
                        }
                        _ => return frame,
                    };
                    let chain = ref_of(attrs, at::SPECIFICATION)
                        .or_else(|| ref_of(attrs, at::ABSTRACT_ORIGIN))
                        .and_then(|r| self.rd.resolve_ref(r));
                    let linkage = self
                        .rd
                        .name(u, attrs, at::LINKAGE_NAME)
                        .or_else(|| self.rd.name(u, attrs, at::MIPS_LINKAGE_NAME));
                    self.globals.push(RawGlobal {
                        // A static local's name is not of the function's scope.
                        name: if parent.routine { own } else { q },
                        linkage,
                        chain,
                        ty: ref_of(attrs, at::TYPE),
                        address,
                        external: has_flag(attrs, at::EXTERNAL),
                    });
                }
            }
            tag::UNSPECIFIED_PARAMETERS => {
                if let (Some(fi), true) = (parent.func, parent.direct) {
                    self.funcs[fi].variadic = true;
                } else if let Some(method) = parent
                    .method
                    .and_then(|di| self.defs[di].virtuals.last_mut())
                {
                    method.variadic = true;
                }
            }
            _ => {}
        }
        frame
    }

    // -----------------------------------------------------------------------
    // Type resolution

    fn scope_name(&self, d: DieRef) -> Option<&String> {
        self.scope_names
            .get(&d)
            .or_else(|| self.scope_names_types.get(&d))
    }

    fn ty_opt(&mut self, r: Option<RefOrSig>, depth: usize) -> Ty {
        if depth == 0 {
            // A new type expression.
            self.ty_nodes = 0;
        }
        match r {
            None => Ty::Void,
            Some(r) => match self.rd.resolve_ref(r) {
                Some(d) => self.ty_at(d, depth),
                None => {
                    self.cuts += 1;
                    let reason = match r {
                        RefOrSig::Sig(_) => "type signature not found",
                        _ => "type reference into a supplementary file or of an unread form",
                    };
                    Ty::Unknown {
                        reason: reason.into(),
                        size: None,
                    }
                }
            },
        }
    }

    fn ty_at(&mut self, d: DieRef, depth: usize) -> Ty {
        if depth > MAX_TYPE_DEPTH {
            self.cuts += 1;
            return Ty::Unknown {
                reason: "type nesting too deep".into(),
                size: None,
            };
        }
        // Type expressions share subtrees (a function type whose parameters
        // are function types ...): bound the nodes of one expression and of
        // one unit so that sharing cannot blow up when expanded.
        let budget_left = self
            .unit_ty_budget
            .min(MAX_TY_NODES.saturating_sub(self.ty_nodes));
        if let Some((t, n, hits)) = self.memo.get(&d) {
            if *n <= budget_left {
                self.ty_nodes += n;
                self.unit_ty_budget -= n;
                let t = t.clone();
                self.decl_hits.extend(hits.iter().cloned());
                return t;
            }
        }
        if budget_left == 0 || self.memo.contains_key(&d) {
            self.cuts += 1;
            if self.unit_ty_budget == 0 && !self.unit_ty_cut {
                self.unit_ty_cut = true;
                self.out
                    .problem("type node bound of a unit reached; later types are Unknown");
            }
            return Ty::Unknown {
                reason: "type too large".into(),
                size: None,
            };
        }
        self.ty_nodes += 1;
        self.unit_ty_budget -= 1;
        if self.visiting.contains(&d) {
            self.cuts += 1;
            return Ty::Unknown {
                reason: "type reference cycle".into(),
                size: None,
            };
        }
        let Some((u, die)) = self.rd.die_at(d) else {
            return Ty::Unknown {
                reason: format!("unreadable type reference 0x{:x}", d.off),
                size: None,
            };
        };
        self.visiting.push(d);
        let c0 = self.cuts;
        let mark = self.decl_hits.len();
        let t = self.build_ty(d, &u, &die, depth);
        self.visiting.pop();
        if self.cuts == c0 {
            let n = ty_nodes(&t);
            let hits = self.decl_hits[mark..].to_vec();
            self.memo.insert(d, (t.clone(), n, hits));
        }
        t
    }

    fn build_ty(&mut self, d: DieRef, u: &Unit, die: &Die<'a>, depth: usize) -> Ty {
        let a = &die.attrs;
        let size = find(a, at::BYTE_SIZE).and_then(const_u);
        let inner = ref_of(a, at::TYPE);
        match die.tag {
            tag::BASE_TYPE => {
                let name = self.rd.name(u, a, at::NAME).unwrap_or_default();
                let size = size
                    .or_else(|| {
                        find(a, at::BIT_SIZE)
                            .and_then(const_u)
                            .map(|b| b.div_ceil(8))
                    })
                    .unwrap_or(0);
                let encoding = match find(a, at::ENCODING).and_then(const_u) {
                    Some(1) | Some(7) | Some(0x10) => Encoding::Unsigned,
                    Some(2) => Encoding::Bool,
                    Some(4) => Encoding::Float,
                    Some(5) => Encoding::Signed,
                    Some(6) => Encoding::SignedChar,
                    Some(8) => Encoding::UnsignedChar,
                    _ => Encoding::Other,
                };
                Ty::Base {
                    name,
                    size: u32::try_from(size).unwrap_or(u32::MAX),
                    encoding,
                }
            }
            tag::POINTER_TYPE | tag::REFERENCE_TYPE | tag::RVALUE_REFERENCE_TYPE => {
                let to = self.ty_opt(inner, depth + 1);
                Ty::Pointer {
                    to: Box::new(to),
                    size: size
                        .and_then(|s| u32::try_from(s).ok())
                        .unwrap_or(u.addr_size as u32),
                    reference: die.tag != tag::POINTER_TYPE,
                }
            }
            tag::CONST_TYPE | tag::VOLATILE_TYPE => {
                let t = self.ty_opt(inner, depth + 1);
                let (c, v) = (die.tag == tag::CONST_TYPE, die.tag == tag::VOLATILE_TYPE);
                match t {
                    Ty::Qualified {
                        ty,
                        is_const,
                        is_volatile,
                    } => Ty::Qualified {
                        ty,
                        is_const: is_const || c,
                        is_volatile: is_volatile || v,
                    },
                    t => Ty::Qualified {
                        ty: Box::new(t),
                        is_const: c,
                        is_volatile: v,
                    },
                }
            }
            tag::RESTRICT_TYPE | tag::ATOMIC_TYPE | tag::IMMUTABLE_TYPE => {
                self.ty_opt(inner, depth + 1)
            }
            tag::STRUCTURE_TYPE
            | tag::CLASS_TYPE
            | tag::UNION_TYPE
            | tag::ENUMERATION_TYPE
            | tag::TYPEDEF => {
                if let Some(s) = ref_of(a, at::SIGNATURE) {
                    return self.ty_opt(Some(s), depth + 1);
                }
                let kind = def_kind(die.tag).unwrap_or(DefKind::Struct);
                let mut name = match self.scope_name(d) {
                    Some(n) => n.clone(),
                    None => match self.rd.name(u, a, at::NAME) {
                        Some(n) => n,
                        None => {
                            return Ty::Named {
                                kind,
                                name: anon_name(kind, d),
                            };
                        }
                    },
                };
                // A definition of this unit is the one the reference names,
                // even where another of the unit has its name; any other
                // DIE (a declaration, a type of another unit) stands for
                // whatever the name turns out to be.
                match self.unit_defs.get(&d) {
                    Some(&i) => {
                        if self.unit_dup.contains(&(kind, name.clone())) {
                            name = format!("{name}{UNIT_NAME_MARK}{i}");
                        }
                    }
                    None => {
                        self.decl_hits.push((kind, name.clone()));
                        if self.unit_names.contains(&(kind, name.clone())) {
                            name.push(DECL_NAME_MARK);
                        }
                    }
                }
                Ty::Named { kind, name }
            }
            tag::ARRAY_TYPE => {
                let elem = self.ty_opt(inner, depth + 1);
                let mut counts: Vec<Option<u64>> = Vec::new();
                for (_, c) in self.type_children(u, die) {
                    if c.tag != tag::SUBRANGE_TYPE {
                        continue;
                    }
                    counts.push(subrange_count(&c.attrs));
                    if counts.len() > MAX_TYPE_DEPTH {
                        break;
                    }
                }
                if counts.is_empty() {
                    counts.push(None);
                }
                if depth + counts.len() > MAX_TYPE_DEPTH + 1 {
                    self.cuts += 1;
                    return Ty::Unknown {
                        reason: "array nesting too deep".into(),
                        size,
                    };
                }
                let mut t = elem;
                for c in counts.into_iter().rev() {
                    t = Ty::Array {
                        of: Box::new(t),
                        count: c,
                    };
                }
                t
            }
            tag::SUBROUTINE_TYPE => {
                let ret = match inner {
                    None => None,
                    Some(_) => Some(self.ty_opt(inner, depth + 1)),
                };
                let mut sig = Signature {
                    ret,
                    params: Vec::new(),
                    variadic: false,
                    calling_convention: find(a, at::CALLING_CONVENTION)
                        .and_then(const_u)
                        .and_then(calling_convention),
                };
                for (_, c) in self.type_children(u, die) {
                    match c.tag {
                        tag::FORMAL_PARAMETER => {
                            let n = self.rd.name(u, &c.attrs, at::NAME).unwrap_or_default();
                            let t = self.ty_opt(ref_of(&c.attrs, at::TYPE), depth + 1);
                            sig.params.push((n, t));
                        }
                        tag::UNSPECIFIED_PARAMETERS => sig.variadic = true,
                        _ => {}
                    }
                }
                Ty::Function(Box::new(sig))
            }
            tag::PTR_TO_MEMBER_TYPE => Ty::Unknown {
                reason: "pointer to member".into(),
                size,
            },
            tag::UNSPECIFIED_TYPE => {
                let name = self.rd.name(u, a, at::NAME).unwrap_or_default();
                if name == "decltype(nullptr)" || name == "nullptr_t" || name == "std::nullptr_t" {
                    Ty::Base {
                        name,
                        size: size.map(|s| s as u32).unwrap_or(u.addr_size as u32),
                        encoding: Encoding::Unsigned,
                    }
                } else {
                    Ty::Unknown {
                        reason: format!("unspecified type {name}"),
                        size,
                    }
                }
            }
            t => Ty::Unknown {
                reason: format!("DWARF tag 0x{t:x}"),
                size,
            },
        }
    }

    /// The children of a type DIE, with the DIEs parsed for them charged to
    /// the unit's type budget.
    ///
    /// A type whose expansion was cut (depth, cycle, budget) is not kept in
    /// the memo, because the cut depends on where it was reached, so every
    /// reference expands it again. The expansion costs one budget unit a
    /// node, but an array or subroutine type also walks its children: up to
    /// 4,096 of them and 65,536 skipped descendants for that one unit. With
    /// the walk charged, the DIEs parsed for types in a unit stay within
    /// its budget (16 per unit byte plus 65,536) and one last walk.
    fn type_children(&mut self, u: &Unit, die: &Die<'a>) -> Vec<(DieRef, Die<'a>)> {
        let mut parsed = 0usize;
        let children = self.rd.children_counted(u, die, &mut parsed);
        self.unit_ty_budget = self.unit_ty_budget.saturating_sub(parsed);
        children
    }

    /// The byte size of a type DIE, through typedefs and qualifiers.
    fn type_size(&self, r: Option<RefOrSig>, depth: usize) -> Option<u64> {
        if depth > MAX_TYPE_DEPTH {
            return None;
        }
        let d = self.rd.resolve_ref(r?)?;
        let (_, die) = self.rd.die_at(d)?;
        if let Some(s) = find(&die.attrs, at::BYTE_SIZE).and_then(const_u) {
            return Some(s);
        }
        if let Some(s) = ref_of(&die.attrs, at::SIGNATURE) {
            return self.type_size(Some(s), depth + 1);
        }
        match die.tag {
            tag::TYPEDEF
            | tag::CONST_TYPE
            | tag::VOLATILE_TYPE
            | tag::RESTRICT_TYPE
            | tag::ATOMIC_TYPE => self.type_size(ref_of(&die.attrs, at::TYPE), depth + 1),
            _ => None,
        }
    }

    /// Whether a type is a signed integer, through typedefs and qualifiers.
    fn type_signed(&self, r: Option<RefOrSig>, depth: usize) -> Option<bool> {
        if depth > MAX_TYPE_DEPTH {
            return None;
        }
        let d = self.rd.resolve_ref(r?)?;
        let (_, die) = self.rd.die_at(d)?;
        match die.tag {
            tag::BASE_TYPE => match find(&die.attrs, at::ENCODING).and_then(const_u) {
                Some(5) | Some(6) => Some(true),
                Some(_) => Some(false),
                None => None,
            },
            tag::TYPEDEF | tag::CONST_TYPE | tag::VOLATILE_TYPE => {
                self.type_signed(ref_of(&die.attrs, at::TYPE), depth + 1)
            }
            _ => None,
        }
    }

    // -----------------------------------------------------------------------
    // Resolution and merging of one unit

    fn chain_info(&mut self, start: Option<DieRef>) -> ChainInfo {
        let mut ci = ChainInfo::default();
        let mut cur = start;
        for _ in 0..MAX_CHAIN {
            let Some(d) = cur else { break };
            let Some((u, die)) = self.rd.die_at(d) else {
                break;
            };
            if ci.name.is_none() {
                ci.name = match self.scope_name(d) {
                    Some(n) => Some(n.clone()),
                    None => self.rd.name(&u, &die.attrs, at::NAME),
                };
            }
            if ci.linkage.is_none() {
                ci.linkage = self
                    .rd
                    .name(&u, &die.attrs, at::LINKAGE_NAME)
                    .or_else(|| self.rd.name(&u, &die.attrs, at::MIPS_LINKAGE_NAME));
            }
            if ci.ty.is_none() {
                ci.ty = ref_of(&die.attrs, at::TYPE);
            }
            ci.external |= has_flag(&die.attrs, at::EXTERNAL);
            if ci.cc.is_none() {
                ci.cc = find(&die.attrs, at::CALLING_CONVENTION)
                    .and_then(const_u)
                    .and_then(calling_convention);
            }
            if die.children && !ci.variadic {
                ci.variadic = self
                    .rd
                    .children(&u, &die)
                    .iter()
                    .any(|(_, c)| c.tag == tag::UNSPECIFIED_PARAMETERS);
            }
            cur = ref_of(&die.attrs, at::SPECIFICATION)
                .or_else(|| ref_of(&die.attrs, at::ABSTRACT_ORIGIN))
                .and_then(|r| self.rd.resolve_ref(r));
        }
        ci
    }

    fn var(&mut self, v: RawVar) -> Variable {
        let mut name = v.name;
        let mut ty_ref = v.ty;
        if (name.is_none() || ty_ref.is_none()) && v.origin.is_some() {
            let ci = self.chain_info(v.origin);
            if name.is_none() {
                name = ci.name;
            }
            if ty_ref.is_none() {
                ty_ref = ci.ty;
            }
        }
        let ty = self.ty_opt(ty_ref, 0);
        Variable {
            name: name.unwrap_or_default(),
            ty,
            location: v.loc,
        }
    }

    fn resolve_unit(&mut self, u: &Unit) {
        let defs = std::mem::take(&mut self.defs);
        let funcs = std::mem::take(&mut self.funcs);
        let globals = std::mem::take(&mut self.globals);

        // The unit's named definitions by DIE, and the names two share.
        self.unit_defs.clear();
        self.unit_dup.clear();
        self.unit_names.clear();
        self.decl_hits.clear();
        self.memo.clear();
        let mut seen: HashSet<NameRef> = HashSet::new();
        for (i, rd) in defs.iter().enumerate() {
            if rd.decl || rd.anonymous {
                continue;
            }
            self.unit_defs.insert(rd.die, i);
            if let Some(spec) = rd.spec {
                self.unit_defs.entry(spec).or_insert(i);
            }
            let key = (rd.kind, rd.name.clone());
            self.unit_names.insert(key.clone());
            if !seen.insert(key.clone()) {
                self.unit_dup.insert(key);
            }
        }

        // The member functions each definition has code for.
        let mut addresses: HashMap<usize, Vec<u64>> = HashMap::new();
        for f in &funcs {
            let Some(chain) = f.chain else { continue };
            let owner = self.member_decls.get(&chain).or_else(|| {
                self.member_specs
                    .get(&chain)
                    .and_then(|spec| self.member_decls.get(spec))
            });
            if let Some(&owner) = owner {
                let list = addresses.entry(owner).or_default();
                if list.len() < MAX_MEMBER_ADDRESSES && !list.contains(&f.low) {
                    list.push(f.low);
                }
            }
        }

        // Definitions.
        let mut resolved: Vec<TypeDef> = Vec::with_capacity(defs.len());
        let mut resolved_hits: Vec<Vec<NameRef>> = Vec::with_capacity(defs.len());
        for (index, rd) in defs.into_iter().enumerate() {
            let mark = self.decl_hits.len();
            if rd.cut {
                self.out.problem(format!(
                    "{} {}: more than {MAX_MEMBERS} members; the rest were cut",
                    kind_word(rd.kind),
                    rd.name
                ));
            }
            let name = if !rd.decl && self.unit_dup.contains(&(rd.kind, rd.name.clone())) {
                format!("{}{UNIT_NAME_MARK}{index}", rd.name)
            } else {
                rd.name
            };
            let mut td = TypeDef::new(rd.kind, name);
            td.anonymous = rd.anonymous;
            td.size = rd.size;
            td.align = rd.align;
            td.declaration_only = rd.decl;
            td.member_linkage = rd.member_linkage;
            td.member_functions = rd.member_functions;
            td.pass_by_reference = rd.pass_by_reference;
            td.members_cut = rd.cut;
            td.member_addresses = addresses.remove(&index).unwrap_or_default();
            if rd.kind == DefKind::Typedef || rd.kind == DefKind::Enum {
                if rd.target.is_some() || rd.kind == DefKind::Typedef {
                    td.target = Some(self.ty_opt(rd.target, 0));
                }
            }
            let signed = if rd.kind == DefKind::Enum {
                self.type_signed(rd.target, 0)
            } else {
                None
            };
            for (n, a) in rd.enumerators {
                let v = match a.val {
                    Val::S(x) => x,
                    Val::U(x) => match (a.form, signed) {
                        (form::DATA1 | form::DATA2 | form::DATA4 | form::DATA8, Some(true)) => {
                            const_s_ext(&a).unwrap_or(x as i64)
                        }
                        _ => x as i64,
                    },
                    _ => 0,
                };
                td.enumerators.push((n, v));
            }
            for f in rd.fields {
                let ty = self.ty_opt(f.ty, 0);
                let (offset, bits) = match f.bits {
                    Bits::None => (f.offset, None),
                    Bits::DataBit { offset, size } => {
                        let unit = self.type_size(f.ty, 0);
                        place_bits(offset as i128, size, unit)
                    }
                    Bits::Old {
                        unit,
                        byte_size,
                        bit_offset,
                        size,
                    } => {
                        let bs = byte_size.or_else(|| self.type_size(f.ty, 0));
                        match bs {
                            Some(bs) => {
                                let total = unit as i128 * 8 + bs as i128 * 8
                                    - bit_offset as i128
                                    - size as i128;
                                place_bits(total, size, Some(bs))
                            }
                            None => (unit, Some((0, size))),
                        }
                    }
                };
                td.fields.push(Field {
                    name: f.name,
                    ty,
                    offset,
                    bits,
                });
            }
            // The table pointer is a member of the class that brings it.
            td.virtual_table = td
                .fields
                .iter()
                .any(|field| field.offset == 0 && field.name.starts_with("_vptr"));
            for function in rd.virtuals {
                let ret = function.ret.map(|ret| self.ty_opt(Some(ret), 0));
                let params = function
                    .params
                    .into_iter()
                    .map(|(name, ty)| (name, self.ty_opt(ty, 0)))
                    .collect();
                td.virtuals.push(Virtual {
                    offset: function.index.saturating_mul(u64::from(u.addr_size)),
                    name: function.name,
                    signature: Signature {
                        ret,
                        params,
                        variadic: function.variadic,
                        calling_convention: None,
                    },
                });
            }
            resolved.push(td);
            resolved_hits.push(self.decl_hits.split_off(mark));
        }

        // Functions.
        let mut out_funcs: Vec<Function> = Vec::with_capacity(funcs.len());
        let mut out_funcs_hits: Vec<Vec<NameRef>> = Vec::with_capacity(funcs.len());
        let mut out_funcs_zero: Vec<Option<usize>> = Vec::with_capacity(funcs.len());
        for f in funcs {
            let mark = self.decl_hits.len();
            let ci = if f.chain.is_some() {
                self.chain_info(f.chain)
            } else {
                ChainInfo::default()
            };
            let linkage = f.linkage.or(ci.linkage);
            let name = f
                .name
                .or(ci.name)
                .or_else(|| linkage.clone())
                .unwrap_or_else(|| format!("__anon_func_{:x}", f.low));
            let ret_ref = f.ret.or(ci.ty);
            // What another unit says of the function may hold its types.
            let untyped = !self.unit_typed
                && f.chain
                    .is_none_or(|at| at.sect == u.sect && (u.off..u.end as u64).contains(&at.off));
            let ret = match ret_ref {
                None => None,
                Some(_) => Some(self.ty_opt(ret_ref, 0)),
            };
            if f.vars_cut {
                self.out.problem(format!(
                    "function {name}: more than {} variables; the rest were cut",
                    self.limits.max_variables_per_function
                ));
            }
            let params: Vec<Variable> = f.params.into_iter().map(|v| self.var(v)).collect();
            let locals: Vec<Variable> = f.locals.into_iter().map(|v| self.var(v)).collect();
            let mut held = Held {
                vars: Vec::new(),
                inner: f.inner,
                sharing: match self.unit_sharing {
                    Sharing::Unoptimized if f.optimized => Sharing::Objects,
                    sharing => sharing,
                },
                lost: f.held_lost || f.vars_cut,
            };
            for (var, pieces) in f.held {
                let var = self.var(var);
                held.vars
                    .extend(pieces.into_iter().map(|(location, bytes)| HeldVar {
                        var: Variable {
                            location,
                            ..var.clone()
                        },
                        bytes,
                    }));
            }
            let signature = Signature {
                ret,
                params: params
                    .iter()
                    .map(|p| (p.name.clone(), p.ty.clone()))
                    .collect(),
                variadic: f.variadic || ci.variadic,
                calling_convention: f.cc.or(ci.cc),
            };
            let linkage_name = linkage.filter(|l| *l != name);
            // At 0: the one symbol there that is this function's, or none
            // (a linker's tombstone).
            let zero = if f.low == 0 {
                match self.zero_symbol(
                    true,
                    f.external || ci.external,
                    &name,
                    linkage_name.as_deref(),
                ) {
                    Some(at) => Some(at),
                    None => {
                        self.decl_hits.truncate(mark);
                        continue;
                    }
                }
            } else {
                None
            };
            out_funcs_zero.push(zero);
            out_funcs.push(Function {
                name,
                linkage_name,
                low: f.low,
                high: f.high,
                signature,
                params,
                locals,
                external: f.external || ci.external,
                clone: f.clone,
                untyped,
                params_unpaired: false,
                param_records: None,
                publics: None,
                other_names: Vec::new(),
                assembly: false,
                held,
            });
            out_funcs_hits.push(self.decl_hits.split_off(mark));
        }

        // Globals.
        let mut out_globals: Vec<Global> = Vec::with_capacity(globals.len());
        let mut out_globals_hits: Vec<Vec<NameRef>> = Vec::with_capacity(globals.len());
        let mut out_globals_zero: Vec<Option<usize>> = Vec::with_capacity(globals.len());
        for g in globals {
            let mark = self.decl_hits.len();
            let ci = if g.chain.is_some() {
                self.chain_info(g.chain)
            } else {
                ChainInfo::default()
            };
            let linkage = g.linkage.or(ci.linkage);
            let Some(name) = g.name.or(ci.name).or_else(|| linkage.clone()) else {
                continue;
            };
            let ty_ref = g.ty.or(ci.ty);
            let ty = self.ty_opt(ty_ref, 0);
            let linkage_name = linkage.filter(|l| *l != name);
            let zero = if g.address == 0 {
                match self.zero_symbol(
                    false,
                    g.external || ci.external,
                    &name,
                    linkage_name.as_deref(),
                ) {
                    Some(at) => Some(at),
                    None => {
                        self.decl_hits.truncate(mark);
                        continue;
                    }
                }
            } else {
                None
            };
            out_globals_zero.push(zero);
            out_globals.push(Global {
                name,
                linkage_name,
                address: g.address,
                ty,
                publics: 0,
                room: None,
            });
            out_globals_hits.push(self.decl_hits.split_off(mark));
        }

        // Merge anonymous definitions with identical ones of earlier units
        // (their names hold DIE offsets, so each unit has its own). One
        // anonymous type may refer to another, so repeat until no more
        // merge, innermost (latest) first.
        let mut rename: HashMap<String, String> = HashMap::new();
        let mut drop = vec![false; resolved.len()];
        let anon: Vec<usize> = (0..resolved.len())
            .filter(|&i| resolved[i].anonymous)
            .collect();
        let anon_key = |td: &TypeDef| {
            let mut k = td.clone();
            k.name.clear();
            format!("{k:?}")
        };
        for _ in 0..MAX_TYPE_DEPTH {
            let mut changed = false;
            for &i in anon.iter().rev() {
                if drop[i] {
                    continue;
                }
                rename_def(&mut resolved[i], &rename);
                if let Some(existing) = self.anon_index.get(&anon_key(&resolved[i])) {
                    if *existing != resolved[i].name {
                        rename.insert(resolved[i].name.clone(), existing.clone());
                        drop[i] = true;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        for &i in anon.iter().rev() {
            if drop[i] {
                continue;
            }
            rename_def(&mut resolved[i], &rename);
            let key = anon_key(&resolved[i]);
            match self.anon_index.get(&key) {
                Some(existing) if *existing != resolved[i].name => {
                    rename.insert(resolved[i].name.clone(), existing.clone());
                    drop[i] = true;
                }
                Some(_) => {}
                None => {
                    self.anon_index.insert(key, resolved[i].name.clone());
                }
            }
        }
        if !rename.is_empty() {
            for (i, td) in resolved.iter_mut().enumerate() {
                if !drop[i] {
                    rename_def(td, &rename);
                }
            }
            for f in &mut out_funcs {
                if let Some(r) = &mut f.signature.ret {
                    rename_ty(r, &rename);
                }
                for p in &mut f.signature.params {
                    rename_ty(&mut p.1, &rename);
                }
                for v in variables(f) {
                    rename_ty(&mut v.ty, &rename);
                }
            }
            for g in &mut out_globals {
                rename_ty(&mut g.ty, &rename);
            }
        }

        // Store the definitions, those sharing a name first, and learn the
        // name each is stored under (`name#2` for a second definition of a
        // name): the unit's references to it name that.
        // Those that name a type of the unit by a declaration come last:
        // the name of each of the unit's definitions is known by then.
        let first_new = self.out.types.len();
        let mut stored: HashMap<String, String> = HashMap::new();
        let mut placed: HashMap<NameRef, String> = HashMap::new();
        let declared = |td: &TypeDef| def_names(td, &|name| name.ends_with(DECL_NAME_MARK));
        let mut order: Vec<usize> = (0..resolved.len()).collect();
        order.sort_by_key(|&i| {
            (
                declared(&resolved[i]),
                !resolved[i].name.contains(UNIT_NAME_MARK),
            )
        });
        let mut resolved: Vec<Option<TypeDef>> = resolved.into_iter().map(Some).collect();
        for i in order {
            let Some(mut td) = resolved[i].take() else {
                continue;
            };
            if drop[i] {
                continue;
            }
            rename_def(&mut td, &stored);
            for ty in virtual_types(&mut td.virtuals) {
                resolve_declared(ty, &placed);
            }
            for f in &mut td.fields {
                resolve_declared(&mut f.ty, &placed);
            }
            if let Some(t) = &mut td.target {
                resolve_declared(t, &placed);
            }
            let used = td.name.clone();
            if let Some((base, _)) = used.split_once(UNIT_NAME_MARK) {
                td.name = base.to_owned();
            }
            let definition = !td.declaration_only && !td.anonymous;
            let kind = td.kind;
            let hits = std::mem::take(&mut resolved_hits[i]);
            match self.add_def(td, u, hits) {
                Some(at) if definition => {
                    let name = self.out.types[at].name.clone();
                    placed.insert((kind, used.clone()), name.clone());
                    if name != used {
                        stored.insert(used, name);
                    }
                }
                // Not stored (too many definitions of its name): the
                // unit's references to it must not name another one.
                None if definition && !used.contains(UNIT_NAME_MARK) => {
                    let dropped = format!("{used}{UNIT_NAME_MARK}");
                    stored.insert(used, dropped);
                }
                _ => {}
            }
        }
        let unresolved =
            |name: &str| name.contains(UNIT_NAME_MARK) || name.ends_with(DECL_NAME_MARK);
        for at in first_new..self.out.types.len() {
            let td = &mut self.out.types[at];
            rename_def(td, &stored);
            for ty in virtual_types(&mut td.virtuals) {
                unknown_names(ty, &unresolved);
            }
            for f in &mut td.fields {
                unknown_names(&mut f.ty, &unresolved);
            }
            if let Some(t) = &mut td.target {
                unknown_names(t, &unresolved);
            }
        }
        for ((f, hits), zero) in out_funcs
            .into_iter()
            .zip(out_funcs_hits)
            .zip(out_funcs_zero)
        {
            if let Some(at) = zero {
                *self.zero_claims.entry(at).or_default() += 1;
            }
            let mut f = f;
            rename_function(&mut f, &stored);
            resolve_function(&mut f, &placed);
            // How many bytes such a variable has is not known.
            f.held.lost |= (f.held.vars.iter()).any(|held| ty_names(&held.var.ty, &unresolved));
            if function_names(&f, &unresolved) {
                self.out.problem(format!(
                    "function {}: a type its signature or variables name could not be told \
                     from another of its name in the unit; not loaded",
                    f.name
                ));
                continue;
            }
            if self
                .seen_funcs
                .insert((f.low, f.name.clone()), ())
                .is_some()
            {
                continue;
            }
            if !self.room() {
                break;
            }
            if let Some(at) = zero {
                self.zero_pick.insert((true, f.name.clone()), at);
            }
            self.out.functions.push(f);
            self.func_hits.push(hits);
        }
        for ((g, hits), zero) in out_globals
            .into_iter()
            .zip(out_globals_hits)
            .zip(out_globals_zero)
        {
            if let Some(at) = zero {
                *self.zero_claims.entry(at).or_default() += 1;
            }
            let mut g = g;
            rename_ty(&mut g.ty, &stored);
            resolve_declared(&mut g.ty, &placed);
            if ty_names(&g.ty, &unresolved) {
                self.out.problem(format!(
                    "global {}: its type could not be told from another of its name in the \
                     unit; not loaded",
                    g.name
                ));
                continue;
            }
            if self
                .seen_globals
                .insert((g.address, g.name.clone()), ())
                .is_some()
            {
                continue;
            }
            if !self.room() {
                break;
            }
            if let Some(at) = zero {
                self.zero_pick.insert((false, g.name.clone()), at);
            }
            self.out.globals.push(g);
            self.global_hits.push(hits);
        }
    }

    /// The symbol at 0 of `function`'s kind that an entry of `name` (or
    /// `linkage`, the symbol's name where the two differ) names.
    /// The symbol at 0 an entry at 0 is, where exactly one qualifies:
    /// of its kind (a function: `STT_FUNC` or `STT_GNU_IFUNC`; a variable:
    /// `STT_OBJECT`), named by its linkage name (else its name), global or weak
    /// where the entry is external (`DW_AT_external`) and local where not,
    /// and a local one listed after an `STT_FILE` symbol named as the
    /// entry's compile unit (basenames), with no other in between and no
    /// other of that name in its table. A name
    /// alone does not tell a removed static from a kept one of another
    /// file, or a removed static from a kept global of its name.
    fn zero_symbol(
        &self,
        function: bool,
        external: bool,
        name: &str,
        linkage: Option<&str>,
    ) -> Option<usize> {
        let mut found = self
            .rd
            .s
            .at_zero
            .iter()
            .enumerate()
            .filter(|(_, symbol)| {
                symbol.function == function
                    && symbol.name == linkage.unwrap_or(name)
                    && symbol.global == external
                    && (external || symbol.file.is_some() && symbol.file == self.unit_file)
            })
            .map(|(at, _)| at);
        let first = found.next()?;
        found.next().is_none().then_some(first)
    }

    /// Keeps an entry at address 0 only where it is a symbol at 0
    /// ([`Ctx::zero_symbol`]) no other entry claims: GNU ld writes 0 for the
    /// functions and variables --gc-sections removed, also in an image
    /// whose code or data starts at 0. Two entries claiming one symbol at 0
    /// (two static functions of one name and file, one removed): which is
    /// real is not known, and neither is loaded.
    fn keep_named_at_zero(&mut self) {
        if self.rd.s.at_zero.is_empty() {
            return;
        }
        let mut shared: Vec<String> = Vec::new();
        let mut keep = |cx: &Self, function: bool, name: &str| {
            let Some(&at) = cx.zero_pick.get(&(function, name.to_owned())) else {
                return false;
            };
            let claims = cx.zero_claims.get(&at).copied().unwrap_or(0);
            if claims != 1 {
                shared.push(format!(
                    "{} {name}: {claims} entries at address 0 name the one symbol {} there; \
                     not loaded",
                    if function { "function" } else { "global" },
                    cx.rd.s.at_zero[at].name
                ));
            }
            claims == 1
        };
        let functions = std::mem::take(&mut self.out.functions);
        let func_hits = std::mem::take(&mut self.func_hits);
        for (f, hits) in functions.into_iter().zip(func_hits) {
            if f.low != 0 || keep(self, true, &f.name) {
                self.out.functions.push(f);
                self.func_hits.push(hits);
            }
        }
        let globals = std::mem::take(&mut self.out.globals);
        let global_hits = std::mem::take(&mut self.global_hits);
        for (g, hits) in globals.into_iter().zip(global_hits) {
            if g.address != 0 || keep(self, false, &g.name) {
                self.out.globals.push(g);
                self.global_hits.push(hits);
            }
        }
        for problem in shared {
            self.out.problem(problem);
        }
    }

    /// Leaves out what names a type only by a declaration (or a type of
    /// another unit) where the read stored two or more definitions of that
    /// name (`T<64>` and `T<64>#2`): which one it means is not known.
    /// Functions and globals are not loaded; in a type, the reference is
    /// Unknown. One problem line per such name says how many.
    fn leave_out_ambiguous(&mut self) {
        let mut ambiguous: HashSet<NameRef> = HashSet::new();
        for td in &self.out.types {
            if td.declaration_only {
                continue;
            }
            if let Some((base, n)) = td.name.rsplit_once('#')
                && !n.is_empty()
                && n.bytes().all(|b| b.is_ascii_digit())
            {
                ambiguous.insert((td.kind, base.to_owned()));
            }
        }
        if ambiguous.is_empty() {
            return;
        }
        // Per name: functions, globals and types left out or changed.
        let mut counts: HashMap<NameRef, (usize, usize, usize, Option<String>)> = HashMap::new();
        let hit = |hits: &[NameRef]| -> Vec<NameRef> {
            let mut out: Vec<NameRef> = hits
                .iter()
                .filter(|h| ambiguous.contains(*h))
                .cloned()
                .collect();
            out.sort();
            out.dedup();
            out
        };
        let functions = std::mem::take(&mut self.out.functions);
        let func_hits = std::mem::take(&mut self.func_hits);
        for (f, hits) in functions.into_iter().zip(func_hits) {
            let names = hit(&hits);
            if names.is_empty() {
                self.out.functions.push(f);
                self.func_hits.push(hits);
                continue;
            }
            for name in names {
                let entry = counts.entry(name).or_default();
                entry.0 += 1;
                entry.3.get_or_insert_with(|| f.name.clone());
            }
        }
        let globals = std::mem::take(&mut self.out.globals);
        let global_hits = std::mem::take(&mut self.global_hits);
        for (g, hits) in globals.into_iter().zip(global_hits) {
            let names = hit(&hits);
            if names.is_empty() {
                self.out.globals.push(g);
                self.global_hits.push(hits);
                continue;
            }
            for name in names {
                counts.entry(name).or_default().1 += 1;
            }
        }
        for (td, hits) in self.out.types.iter_mut().zip(&self.type_hits) {
            let names = hit(hits);
            if names.is_empty() {
                continue;
            }
            let named = |kind: DefKind, name: &str| names.contains(&(kind, name.to_owned()));
            for ty in virtual_types(&mut td.virtuals) {
                unknown_named(ty, &named);
            }
            for f in &mut td.fields {
                unknown_named(&mut f.ty, &named);
            }
            if let Some(t) = &mut td.target {
                unknown_named(t, &named);
            }
            // Counted where the type shows it as unknown: a reference
            // the unit resolved to its own definition is not.
            for (kind, name) in names {
                let reason = ambiguous_reason(kind, &name);
                let shows = |t: &Ty| {
                    ty_any(
                        t,
                        &|t| matches!(t, Ty::Unknown { reason: r, .. } if *r == reason),
                    )
                };
                if td.fields.iter().any(|f| shows(&f.ty)) || td.target.as_ref().is_some_and(shows) {
                    counts.entry((kind, name)).or_default().2 += 1;
                }
            }
        }
        let mut counts: Vec<_> = counts.into_iter().collect();
        counts.sort();
        for ((kind, name), (functions, globals, types, first)) in counts {
            let example = first.map(|f| format!(" ({f} first)")).unwrap_or_default();
            let count = |n: usize, one: &str, many: &str| {
                format!("{n} {}", if n == 1 { one } else { many })
            };
            let defined = 1 + self
                .out
                .types
                .iter()
                .filter(|td| {
                    td.kind == kind
                        && !td.declaration_only
                        && td
                            .name
                            .strip_prefix(name.as_str())
                            .is_some_and(|rest| rest.starts_with('#'))
                })
                .count();
            self.out.problem(format!(
                "{} {name} names {defined} different types, and a declaration does not say \
                 which: {}{example} and {} that name it only by a declaration were not loaded, \
                 and {} it as unknown",
                kind_word(kind),
                count(functions, "function", "functions"),
                count(globals, "global", "globals"),
                count(types, "type shows", "types show"),
            ));
        }
    }

    fn room(&mut self) -> bool {
        let n = self.out.types.len() + self.out.functions.len() + self.out.globals.len();
        if n >= self.limits.max_items {
            if !self.items_full {
                self.items_full = true;
                self.out.truncated = true;
                self.out.problem(format!(
                    "item bound ({}) reached; later items were not kept",
                    self.limits.max_items
                ));
            }
            self.stop = true;
            return false;
        }
        true
    }

    /// Stores `td`; the index of the stored definition it is, or None
    /// when it was dropped. `hits` are the names it refers to only by a
    /// declaration.
    fn add_def(&mut self, td: TypeDef, u: &Unit, hits: Vec<NameRef>) -> Option<usize> {
        let key = (td.kind, td.name.clone());
        let Some(list) = self.def_index.get(&key) else {
            if !self.room() {
                return None;
            }
            self.def_index.insert(key, vec![self.out.types.len()]);
            self.out.types.push(td);
            self.type_hits.push(hits);
            return Some(self.out.types.len() - 1);
        };
        if td.declaration_only {
            return list.first().copied();
        }
        if let Some(&i) = list.iter().find(|&&i| same_def(&self.out.types[i], &td)) {
            let known = &mut self.out.types[i];
            if known.virtuals != td.virtuals {
                known.virtuals.clear();
            }
            let kept = &mut known.member_addresses;
            for address in td.member_addresses {
                if kept.len() < MAX_MEMBER_ADDRESSES && !kept.contains(&address) {
                    kept.push(address);
                }
            }
            self.type_hits[i].extend(hits);
            return Some(i);
        }
        if let Some(&i) = list.iter().find(|&&i| self.out.types[i].declaration_only) {
            let name = self.out.types[i].name.clone();
            self.out.types[i] = TypeDef { name, ..td };
            self.type_hits[i] = hits;
            return Some(i);
        }
        let n = list.len();
        if n >= MAX_DUPLICATE_DEFS {
            self.out.problem(format!(
                "{} {}: more than {MAX_DUPLICATE_DEFS} different definitions; the one in the unit at 0x{:x} was dropped",
                kind_word(td.kind),
                td.name,
                u.off
            ));
            return None;
        }
        if !self.room() {
            return None;
        }
        let new_name = format!("{}#{}", td.name, n + 1);
        self.out.problem(format!(
            "{} {} is defined differently in the unit at 0x{:x}; kept as {new_name}",
            kind_word(td.kind),
            td.name,
            u.off
        ));
        if let Some(list) = self.def_index.get_mut(&key) {
            list.push(self.out.types.len());
        }
        self.out.types.push(TypeDef {
            name: new_name,
            ..td
        });
        self.type_hits.push(hits);
        Some(self.out.types.len() - 1)
    }
}

#[derive(Default)]
struct ChainInfo {
    name: Option<String>,
    linkage: Option<String>,
    ty: Option<RefOrSig>,
    external: bool,
    cc: Option<String>,
    variadic: bool,
}

fn subrange_count(a: &[Attr]) -> Option<u64> {
    if let Some(c) = find(a, at::COUNT) {
        return match c.val {
            Val::U(v) => Some(v),
            Val::S(v) => u64::try_from(v).ok(),
            _ => None,
        };
    }
    let ub = find(a, at::UPPER_BOUND)?;
    let ub: i128 = match ub.val {
        Val::S(v) => v as i128,
        Val::U(v) => {
            let all = match ub.form {
                form::DATA1 => 0xff,
                form::DATA2 => 0xffff,
                form::DATA4 => 0xffff_ffff,
                _ => u64::MAX,
            };
            if v == all { -1 } else { v as i128 }
        }
        _ => return None,
    };
    let lb: i128 = find(a, at::LOWER_BOUND)
        .and_then(|l| match l.val {
            Val::S(v) => Some(v as i128),
            Val::U(v) => Some(v as i128),
            _ => None,
        })
        .unwrap_or(0);
    let n = ub - lb + 1;
    if n < 0 {
        Some(0)
    } else {
        u64::try_from(n).ok()
    }
}

/// Whether an entry shows that its unit describes types: it is one, or it
/// has one, or it says that a function has a prototype. GCC's `-g1` writes
/// functions by name and place alone, and an absent type there is not
/// `void`; what options produced a unit does not tell (`-g1 -gdwarf-5` has
/// every type).
fn states_type(tag: u16, attrs: &[Attr<'_>]) -> bool {
    def_kind(tag).is_some()
        || tag == tag::BASE_TYPE
        || find(attrs, at::TYPE).is_some()
        || find(attrs, at::PROTOTYPED).is_some()
}

/// Place a bitfield given its absolute bit offset (LSB-relative within
/// little-endian storage): the storage unit of `unit` bytes that holds it,
/// or the containing byte when it does not fit one.
fn place_bits(total: i128, size: u32, unit: Option<u64>) -> (u64, Option<(u32, u32)>) {
    if total < 0 {
        return (0, Some((0, size)));
    }
    if let Some(us) = unit.filter(|u| *u > 0 && *u <= 16) {
        let ub = us as i128 * 8;
        let start = total / ub * ub;
        let bit = total - start;
        if bit + size as i128 <= ub {
            return (
                u64::try_from(start / 8).unwrap_or(0),
                Some((bit as u32, size)),
            );
        }
    }
    (
        u64::try_from(total / 8).unwrap_or(0),
        Some(((total % 8) as u32, size)),
    )
}

fn rename_ty(t: &mut Ty, map: &HashMap<String, String>) {
    match t {
        Ty::Named { name, .. } => {
            if let Some(n) = map.get(name) {
                *name = n.clone();
            }
        }
        Ty::Pointer { to, .. } => rename_ty(to, map),
        Ty::Array { of, .. } => rename_ty(of, map),
        Ty::Qualified { ty, .. } => rename_ty(ty, map),
        Ty::Function(sig) => {
            if let Some(r) = &mut sig.ret {
                rename_ty(r, map);
            }
            for p in &mut sig.params {
                rename_ty(&mut p.1, map);
            }
        }
        Ty::Void | Ty::Base { .. } | Ty::Unknown { .. } => {}
    }
}

/// The types the prototypes of `virtuals` name.
fn virtual_types(virtuals: &mut [Virtual]) -> impl Iterator<Item = &mut Ty> {
    virtuals.iter_mut().flat_map(|function| {
        let signature = &mut function.signature;
        signature
            .ret
            .iter_mut()
            .chain(signature.params.iter_mut().map(|(_, ty)| ty))
    })
}

/// The number of a `DW_AT_vtable_elem_location`: `DW_OP_constu n`.
fn table_index(attr: &Attr) -> Option<u64> {
    let Val::Block([op::CONSTU, number @ ..]) = attr.val else {
        return None;
    };
    let last = number.iter().position(|byte| byte & 0x80 == 0)?;
    (last < 8 && last + 1 == number.len()).then(|| {
        number
            .iter()
            .rev()
            .fold(0, |value, byte| (value << 7) | u64::from(byte & 0x7f))
    })
}

fn rename_def(td: &mut TypeDef, map: &HashMap<String, String>) {
    for ty in virtual_types(&mut td.virtuals) {
        rename_ty(ty, map);
    }
    for f in &mut td.fields {
        rename_ty(&mut f.ty, map);
    }
    if let Some(t) = &mut td.target {
        rename_ty(t, map);
    }
}

/// Every variable of `f`, those that only hold bytes of its frame too.
fn variables(f: &mut Function) -> impl Iterator<Item = &mut Variable> {
    let held = f.held.vars.iter_mut().map(|held| &mut held.var);
    f.params.iter_mut().chain(&mut f.locals).chain(held)
}

fn rename_function(f: &mut Function, map: &HashMap<String, String>) {
    if map.is_empty() {
        return;
    }
    if let Some(r) = &mut f.signature.ret {
        rename_ty(r, map);
    }
    for p in &mut f.signature.params {
        rename_ty(&mut p.1, map);
    }
    for v in variables(f) {
        rename_ty(&mut v.ty, map);
    }
}

/// Whether `t` names a struct, union, enum or typedef `test` holds.
fn ty_names(t: &Ty, test: &dyn Fn(&str) -> bool) -> bool {
    match t {
        Ty::Named { name, .. } => test(name),
        Ty::Pointer { to, .. } => ty_names(to, test),
        Ty::Array { of, .. } => ty_names(of, test),
        Ty::Qualified { ty, .. } => ty_names(ty, test),
        Ty::Function(sig) => {
            sig.ret.as_ref().is_some_and(|r| ty_names(r, test))
                || sig.params.iter().any(|p| ty_names(&p.1, test))
        }
        Ty::Void | Ty::Base { .. } | Ty::Unknown { .. } => false,
    }
}

/// Why a reference to `name` is Unknown where the read stored two or more
/// definitions of it.
fn ambiguous_reason(kind: DefKind, name: &str) -> String {
    format!(
        "{} {name}: the debug information defines more than one type of this name",
        kind_word(kind)
    )
}

/// Whether `t` or a type inside it is one `test` holds for.
fn ty_any(t: &Ty, test: &dyn Fn(&Ty) -> bool) -> bool {
    test(t)
        || match t {
            Ty::Pointer { to, .. } => ty_any(to, test),
            Ty::Array { of, .. } => ty_any(of, test),
            Ty::Qualified { ty, .. } => ty_any(ty, test),
            Ty::Function(sig) => {
                sig.ret.as_ref().is_some_and(|r| ty_any(r, test))
                    || sig.params.iter().any(|p| ty_any(&p.1, test))
            }
            Ty::Named { .. } | Ty::Void | Ty::Base { .. } | Ty::Unknown { .. } => false,
        }
}

/// Whether a field or the target of `td` names a type `test` holds.
fn def_names(td: &TypeDef, test: &dyn Fn(&str) -> bool) -> bool {
    td.fields.iter().any(|f| ty_names(&f.ty, test))
        || td.virtuals.iter().any(|function| {
            let signature = &function.signature;
            (signature.ret.iter())
                .chain(signature.params.iter().map(|(_, ty)| ty))
                .any(|ty| ty_names(ty, test))
        })
        || td.target.as_ref().is_some_and(|t| ty_names(t, test))
}

/// Each name in `t` a declaration gave ([`DECL_NAME_MARK`]): the unit's
/// definition of the name where that is stored under it (`placed`), else
/// Unknown: a definition stored as `name#2` means the read holds another
/// type of the name, which the declaration may mean.
fn resolve_declared(t: &mut Ty, placed: &HashMap<NameRef, String>) {
    match t {
        Ty::Named { kind, name } => {
            if let Some(base) = name.strip_suffix(DECL_NAME_MARK) {
                let base = base.to_owned();
                if placed.get(&(*kind, base.clone())) == Some(&base) {
                    *name = base;
                } else {
                    *t = Ty::Unknown {
                        reason: ambiguous_reason(*kind, &base),
                        size: None,
                    };
                }
            }
        }
        Ty::Pointer { to, .. } => resolve_declared(to, placed),
        Ty::Array { of, .. } => resolve_declared(of, placed),
        Ty::Qualified { ty, .. } => resolve_declared(ty, placed),
        Ty::Function(sig) => {
            if let Some(r) = &mut sig.ret {
                resolve_declared(r, placed);
            }
            for p in &mut sig.params {
                resolve_declared(&mut p.1, placed);
            }
        }
        Ty::Void | Ty::Base { .. } | Ty::Unknown { .. } => {}
    }
}

/// [`resolve_declared`] over `f`'s signature and variables.
fn resolve_function(f: &mut Function, placed: &HashMap<NameRef, String>) {
    if let Some(r) = &mut f.signature.ret {
        resolve_declared(r, placed);
    }
    for p in &mut f.signature.params {
        resolve_declared(&mut p.1, placed);
    }
    for v in variables(f) {
        resolve_declared(&mut v.ty, placed);
    }
}

/// Whether `f`'s signature or variables name a type `test` holds.
fn function_names(f: &Function, test: &dyn Fn(&str) -> bool) -> bool {
    f.signature.ret.as_ref().is_some_and(|r| ty_names(r, test))
        || f.signature.params.iter().any(|p| ty_names(&p.1, test))
        || f.params
            .iter()
            .chain(&f.locals)
            .any(|v| ty_names(&v.ty, test))
}

/// Each name in `t` that `test` holds made Unknown.
fn unknown_names(t: &mut Ty, test: &dyn Fn(&str) -> bool) {
    unknown_named(t, &|_, name| test(name));
}

/// Each named type in `t` that `test` holds for made Unknown.
fn unknown_named(t: &mut Ty, test: &dyn Fn(DefKind, &str) -> bool) {
    match t {
        Ty::Named { kind, name } => {
            if test(*kind, name) {
                let base = name.split(UNIT_NAME_MARK).next().unwrap_or_default();
                *t = Ty::Unknown {
                    reason: ambiguous_reason(*kind, base),
                    size: None,
                };
            }
        }
        Ty::Pointer { to, .. } => unknown_named(to, test),
        Ty::Array { of, .. } => unknown_named(of, test),
        Ty::Qualified { ty, .. } => unknown_named(ty, test),
        Ty::Function(sig) => {
            if let Some(r) = &mut sig.ret {
                unknown_named(r, test);
            }
            for p in &mut sig.params {
                unknown_named(&mut p.1, test);
            }
        }
        Ty::Void | Ty::Base { .. } | Ty::Unknown { .. } => {}
    }
}

fn same_def(a: &TypeDef, b: &TypeDef) -> bool {
    a.kind == b.kind
        && a.size == b.size
        && a.align == b.align
        && a.fields == b.fields
        && a.enumerators == b.enumerators
        && a.target == b.target
        && a.declaration_only == b.declaration_only
        && a.pack == b.pack
        && a.member_functions == b.member_functions
        && a.pass_by_reference == b.pass_by_reference
        && mangled_scope(a) == mangled_scope(b)
}

/// The type as its member functions' linkage names spell it (`U<1l>` where
/// the name says `U<1>`): two types of one name and layout differ when it
/// differs. None when it is not known.
fn mangled_scope(def: &TypeDef) -> Option<Option<String>> {
    let linkage = def.member_linkage.as_deref()?;
    Some(crate::classes::demangle::itanium_symbol(linkage).and_then(|symbol| symbol.scope))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::model::DebugLimits;

    /// A minimal ELF section reader for the fixtures.
    struct Elf {
        data: Vec<u8>,
        le: bool,
        machine: u16,
        sections: Vec<(String, usize, usize)>,
        /// Function and object symbols at 0 in an allocated section (not
        /// in a relocatable object).
        at_zero: Vec<ZeroSymbol>,
    }

    impl Elf {
        fn parse(data: Vec<u8>) -> Elf {
            assert_eq!(&data[..4], b"\x7fELF");
            let is64 = data[4] == 2;
            let le = data[5] == 1;
            let rd = |off: usize, n: usize| -> u64 {
                let mut r = Rd::new(&data, off, le);
                r.un(n).unwrap()
            };
            let machine = rd(18, 2) as u16;
            let (shoff, shentsize, shnum, shstrndx) = if is64 {
                (
                    rd(0x28, 8) as usize,
                    rd(0x3a, 2) as usize,
                    rd(0x3c, 2) as usize,
                    rd(0x3e, 2) as usize,
                )
            } else {
                (
                    rd(0x20, 4) as usize,
                    rd(0x2e, 2) as usize,
                    rd(0x30, 2) as usize,
                    rd(0x32, 2) as usize,
                )
            };
            let relocatable = rd(16, 2) == 1;
            let mut raw = Vec::new();
            let mut headers = Vec::new();
            for i in 0..shnum {
                let b = shoff + i * shentsize;
                let (name, ty, off, size, flags, link) = if is64 {
                    (
                        rd(b, 4) as usize,
                        rd(b + 4, 4),
                        rd(b + 0x18, 8) as usize,
                        rd(b + 0x20, 8) as usize,
                        rd(b + 8, 8),
                        rd(b + 0x28, 4) as usize,
                    )
                } else {
                    (
                        rd(b, 4) as usize,
                        rd(b + 4, 4),
                        rd(b + 0x10, 4) as usize,
                        rd(b + 0x14, 4) as usize,
                        rd(b + 8, 4),
                        rd(b + 0x18, 4) as usize,
                    )
                };
                raw.push((name, ty, off, size));
                headers.push((ty, off, size, flags, link));
            }
            // SHT_SYMTAB and SHT_DYNSYM: function (2, ifunc 10) and
            // object (1) symbols at 0 in an SHF_ALLOC section, local (0)
            // or global and weak (1, 2), with the file (4) symbol last
            // before a local one.
            let mut at_zero = Vec::new();
            for &(ty, off, size, _, link) in &headers {
                if relocatable || (ty != 2 && ty != 11) {
                    continue;
                }
                let names = headers[link].1;
                let entsize = if is64 { 24 } else { 16 };
                let mut source: Option<String> = None;
                let file_at = |s: usize| {
                    let (name, info) = if is64 {
                        (rd(s, 4), rd(s + 4, 1))
                    } else {
                        (rd(s, 4), rd(s + 12, 1))
                    };
                    (info & 0xf == 4).then(|| {
                        let n = cstr_at(Some(&data), (names + name as usize) as u64).unwrap();
                        basename(&String::from_utf8_lossy(n)).to_owned()
                    })
                };
                let files: Vec<String> = (off..off + size)
                    .step_by(entsize)
                    .filter_map(file_at)
                    .collect();
                for s in (off..off + size).step_by(entsize) {
                    let (name, info, shndx, value) = if is64 {
                        (rd(s, 4), rd(s + 4, 1), rd(s + 6, 2), rd(s + 8, 8))
                    } else {
                        (rd(s, 4), rd(s + 12, 1), rd(s + 14, 2), rd(s + 4, 4))
                    };
                    let text = || {
                        let n = cstr_at(Some(&data), (names + name as usize) as u64).unwrap();
                        String::from_utf8_lossy(n).into_owned()
                    };
                    let (kind, bind) = (info & 0xf, info >> 4);
                    if kind == 4 {
                        let name = basename(&text()).to_owned();
                        let unique = files.iter().filter(|f| **f == name).count() == 1;
                        source = unique.then_some(name);
                        continue;
                    }
                    let shndx = shndx as usize;
                    if value != 0
                        || !matches!(kind, 1 | 2 | 10)
                        || bind > 2
                        || shndx == 0
                        || shndx >= headers.len()
                        || headers[shndx].3 & 2 == 0
                    {
                        continue;
                    }
                    let global = bind != 0;
                    let symbol = ZeroSymbol {
                        name: text(),
                        function: kind != 1,
                        global,
                        file: if global { None } else { source.clone() },
                    };
                    if !at_zero.contains(&symbol) {
                        at_zero.push(symbol);
                    }
                }
            }
            let strtab = raw[shstrndx].2;
            let mut sections = Vec::new();
            for (name, ty, off, size) in raw {
                if ty == 8 {
                    continue; // NOBITS
                }
                let n = cstr_at(Some(&data), (strtab + name) as u64).unwrap();
                sections.push((String::from_utf8_lossy(n).into_owned(), off, size));
            }
            Elf {
                data,
                le,
                machine,
                sections,
                at_zero,
            }
        }

        fn get(&self, name: &str) -> Option<&[u8]> {
            let (_, off, size) = self.sections.iter().find(|s| s.0 == name)?;
            self.data.get(*off..*off + *size)
        }

        fn sections(&self) -> Sections<'_> {
            Sections {
                info: self.get(".debug_info"),
                abbrev: self.get(".debug_abbrev"),
                str: self.get(".debug_str"),
                line_str: self.get(".debug_line_str"),
                str_offsets: self.get(".debug_str_offsets"),
                addr: self.get(".debug_addr"),
                ranges: self.get(".debug_ranges"),
                rnglists: self.get(".debug_rnglists"),
                types: self.get(".debug_types"),
                loc: self.get(".debug_loc"),
                loclists: self.get(".debug_loclists"),
                at_zero: &self.at_zero,
            }
        }

        fn arch(&self) -> Arch {
            match self.machine {
                62 => Arch::X86_64,
                3 => Arch::X86,
                183 => Arch::Aarch64,
                40 => Arch::Arm,
                _ => Arch::Other,
            }
        }
    }

    fn fixture(name: &str) -> Elf {
        let p = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/types/dwarf")
            .join(name);
        Elf::parse(std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display())))
    }

    fn load(name: &str) -> DebugInfo {
        let e = fixture(name);
        read(&e.sections(), e.le, e.arch(), &DebugLimits::default())
    }

    const ALL: [&str; 13] = [
        "ranges_gcc_dwarf4_O2.debug",
        "ranges_gcc_dwarf5_O2.debug",
        "c_gcc_dwarf4_O0.elf",
        "c_gcc_dwarf5_O0.debug",
        "c_gcc_dwarf5_O2.debug",
        "c_gcc_dwarf5_dwarf64.debug",
        "c_gcc_dwarf2_O0.debug",
        "c_clang_dwarf5_O0.debug",
        "c_clang_aarch64_dwarf5.debug",
        "c_clang_i386_dwarf3.debug",
        "cpp_gcc_dwarf5_O0.debug",
        "cpp_gcc_dwarf4_types.debug",
        "cpp_clang_dwarf5_types.debug",
    ];

    fn ty(d: &DebugInfo, kind: DefKind, name: &str) -> TypeDef {
        d.types
            .iter()
            .find(|t| t.kind == kind && t.name == name)
            .unwrap_or_else(|| panic!("no {kind:?} {name}"))
            .clone()
    }

    fn func<'d>(d: &'d DebugInfo, name: &str) -> &'d Function {
        d.functions
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no function {name}"))
    }

    fn field<'t>(t: &'t TypeDef, name: &str) -> &'t Field {
        t.fields
            .iter()
            .find(|f| f.name == name)
            .unwrap_or_else(|| panic!("no field {name} in {}", t.name))
    }

    fn named(kind: DefKind, name: &str) -> Ty {
        Ty::Named {
            kind,
            name: name.into(),
        }
    }

    fn base(name: &str, size: u32, encoding: Encoding) -> Ty {
        Ty::Base {
            name: name.into(),
            size,
            encoding,
        }
    }

    fn int() -> Ty {
        base("int", 4, Encoding::Signed)
    }

    fn frame(base: &str, offset: i64) -> Location {
        Location::Frame {
            base: base.into(),
            offset,
        }
    }

    fn ptr(to: Ty) -> Ty {
        Ty::Pointer {
            to: Box::new(to),
            size: 8,
            reference: false,
        }
    }

    fn konst(t: Ty) -> Ty {
        Ty::Qualified {
            ty: Box::new(t),
            is_const: true,
            is_volatile: false,
        }
    }

    /// Facts checked by hand against `llvm-dwarfdump --debug-info` of the C
    /// fixtures (see the fixture README).
    fn check_c_types(d: &DebugInfo, pointer: u32, node_size: u64) {
        let p = |t: Ty| Ty::Pointer {
            to: Box::new(t),
            size: pointer,
            reference: false,
        };
        let flags = ty(d, DefKind::Struct, "flags");
        assert_eq!(flags.size, Some(8));
        // GCC DWARF 4 and clang DWARF 3 give DW_AT_bit_offset (0x1d, 0x18,
        // 0x11, 0x09 from the MSB of 4/4/4/8-byte units); DWARF 5 gives
        // DW_AT_data_bit_offset 0, 3, 8, 15. Both are the same layout.
        assert_eq!(field(&flags, "a").bits, Some((0, 3)));
        assert_eq!(field(&flags, "b").bits, Some((3, 5)));
        assert_eq!(field(&flags, "c").bits, Some((8, 7)));
        assert_eq!(field(&flags, "c").ty, int());
        assert_eq!(field(&flags, "d").bits, Some((15, 40)));
        assert!(flags.fields.iter().all(|f| f.offset == 0));
        let node = ty(d, DefKind::Struct, "node");
        assert_eq!(node.size, Some(node_size));
        assert_eq!(field(&node, "next").ty, p(named(DefKind::Struct, "node")));
        assert_eq!(field(&node, "id").offset, 8.min(pointer as u64));
        let anon = &node.fields[2];
        assert_eq!(anon.name, "");
        let Ty::Named {
            kind: DefKind::Union,
            name,
        } = &anon.ty
        else {
            panic!("{:?}", anon.ty)
        };
        let u = ty(d, DefKind::Union, name);
        assert!(u.anonymous && u.name.starts_with("__anon_union_"));
        assert_eq!(u.size, Some(8));
        assert_eq!(u.fields.len(), 2);
        let Ty::Named {
            kind: DefKind::Struct,
            name,
        } = &field(&node, "pos").ty
        else {
            panic!()
        };
        let s = ty(d, DefKind::Struct, name);
        assert_eq!((s.size, field(&s, "y").offset), (Some(4), 2));
        let m = field(&node, "matrix");
        let inner = Ty::Array {
            of: Box::new(int()),
            count: Some(4),
        };
        assert_eq!(
            m.ty,
            Ty::Array {
                of: Box::new(inner),
                count: Some(3)
            }
        );
        let Ty::Pointer { to, .. } = &field(&node, "callback").ty else {
            panic!()
        };
        let Ty::Function(sig) = &**to else {
            panic!("{to:?}")
        };
        assert!(sig.variadic);
        assert_eq!(sig.ret, Some(int()));
        assert_eq!(sig.params.len(), 2);
        let cvp = &field(&node, "cvp").ty;
        let want = Ty::Qualified {
            ty: Box::new(named(DefKind::Typedef, "u32")),
            is_const: true,
            is_volatile: true,
        };
        assert_eq!(cvp, &p(want));
        let color = ty(d, DefKind::Enum, "color");
        assert_eq!(
            color.enumerators,
            vec![("RED".into(), 0), ("GREEN".into(), 5), ("BLUE".into(), 200)]
        );
        assert_eq!(color.size, Some(4));
        let td = ty(d, DefKind::Typedef, "node_t");
        assert_eq!(td.target, Some(named(DefKind::Struct, "node")));
        let value = ty(d, DefKind::Union, "value");
        assert_eq!(
            field(&value, "bytes").ty,
            Ty::Array {
                of: Box::new(base("char", 1, d_char(d))),
                count: Some(4)
            }
        );
        // Anonymous types appear once even though both units define them.
        let anon_unions = d
            .types
            .iter()
            .filter(|t| t.anonymous && t.kind == DefKind::Union)
            .count();
        assert_eq!(anon_unions, 1);
        let nodes = d
            .types
            .iter()
            .filter(|t| t.name.starts_with("node"))
            .count();
        assert_eq!(nodes, 2, "node and node_t, no node#2");
        assert!(!d.is_partial(), "{:?}", d.problems);
    }

    fn d_char(d: &DebugInfo) -> Encoding {
        // char is unsigned on AArch64.
        let f = func(d, "process");
        match &f.params[2].ty {
            Ty::Pointer { to, .. } => match &**to {
                Ty::Qualified { ty, .. } => match &**ty {
                    Ty::Base { encoding, .. } => *encoding,
                    _ => panic!(),
                },
                _ => panic!(),
            },
            _ => panic!(),
        }
    }

    fn check_c_functions(d: &DebugInfo) {
        let names: Vec<&str> = d.functions.iter().map(|f| f.name.as_str()).collect();
        for n in ["main", "process", "helper", "sum_list", "vsum", "get_scale"] {
            assert!(names.contains(&n), "{n} in {names:?}");
        }
        assert_eq!(d.functions.len(), 6);
        let vsum = func(d, "vsum");
        assert!(vsum.signature.variadic && vsum.external);
        assert!(!func(d, "helper").external);
        let process = func(d, "process");
        let pn: Vec<&str> = process.params.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(pn, ["n", "count", "label"]);
        assert_eq!(process.signature.params.len(), 3);
        assert_eq!(process.signature.params[1], ("count".to_string(), int()));
        assert_eq!(process.signature.ret, Some(int()));
        let ln: Vec<&str> = func(d, "helper")
            .locals
            .iter()
            .map(|p| p.name.as_str())
            .collect();
        assert_eq!(ln, ["t", "inner"], "lexical block locals are flattened");
        let gs: Vec<&str> = d.globals.iter().map(|g| g.name.as_str()).collect();
        for n in ["g_counter", "g_nodes", "g_handler", "scale"] {
            assert!(gs.contains(&n), "{n} in {gs:?}");
        }
        let g = d.globals.iter().find(|g| g.name == "g_nodes").unwrap();
        assert_eq!(
            g.ty,
            Ty::Array {
                of: Box::new(named(DefKind::Struct, "node")),
                count: Some(4)
            }
        );
    }

    #[test]
    fn gcc_dwarf4_matches_llvm_dwarfdump() {
        let d = load("c_gcc_dwarf4_O0.elf");
        assert_eq!(
            (d.format, d.version, d.units, d.units_failed),
            ("dwarf", 4, 2, 0)
        );
        check_c_types(&d, 8, 128);
        check_c_functions(&d);
        // main: DW_AT_low_pc 0x11e3, DW_AT_high_pc 0x1312 (address form).
        let main = func(&d, "main");
        assert_eq!((main.low, main.high), (0x11e3, Some(0x1312)));
        // Frame base DW_OP_call_frame_cfa; argc DW_OP_fbreg -68.
        assert_eq!(main.params[0].location, frame("cfa", -68));
        assert_eq!(
            main.params[1].ty,
            ptr(ptr(base("char", 1, Encoding::SignedChar)))
        );
        // static int calls: DW_OP_addr 0x4248.
        assert_eq!(main.locals[0].name, "calls");
        assert_eq!(
            main.locals[0].location,
            Location::Static { address: 0x4248 }
        );
        let p = func(&d, "process");
        assert_eq!((p.low, p.high), (0x1175, Some(0x11e3)));
        assert_eq!(p.params[0].location, frame("cfa", -40));
        assert_eq!(p.params[0].ty, ptr(named(DefKind::Typedef, "node_t")));
        assert_eq!(
            p.params[2].ty,
            ptr(konst(base("char", 1, Encoding::SignedChar)))
        );
        let sl = func(&d, "sum_list");
        assert_eq!(
            sl.params[0].ty,
            ptr(konst(named(DefKind::Typedef, "node_t")))
        );
        let vsum = func(&d, "vsum");
        assert_eq!(vsum.params[0].location, frame("cfa", -244));
        assert_eq!(vsum.locals[0].ty, named(DefKind::Typedef, "va_list"));
        // g_counter: DW_AT_specification to the extern declaration, DW_OP_addr 0x4010.
        let g = d.globals.iter().find(|g| g.name == "g_counter").unwrap();
        assert_eq!((g.address, &g.ty), (0x4010, &int()));
        let h = d.globals.iter().find(|g| g.name == "g_handler").unwrap();
        assert_eq!(
            (h.address, &h.ty),
            (0x4240, &named(DefKind::Typedef, "handler_t"))
        );
        let ht = ty(&d, DefKind::Typedef, "handler_t");
        let Some(Ty::Pointer { to, .. }) = &ht.target else {
            panic!()
        };
        let Ty::Function(sig) = &**to else { panic!() };
        assert_eq!(sig.params[0].1, ptr(named(DefKind::Typedef, "node_t")));
        assert_eq!(sig.params[1].1, ptr(Ty::Void));
    }

    #[test]
    fn gcc_dwarf5_dwarf64_and_dwarf2_agree() {
        for n in ["c_gcc_dwarf5_O0.debug", "c_gcc_dwarf5_dwarf64.debug"] {
            let d = load(n);
            assert_eq!(d.version, 5, "{n}");
            check_c_types(&d, 8, 128);
            check_c_functions(&d);
            let main = func(&d, "main");
            assert_eq!((main.low, main.high), (0x11e3, Some(0x1312)));
            assert_eq!(main.params[0].location, frame("cfa", -68));
        }
        let d = load("c_gcc_dwarf2_O0.debug");
        assert_eq!(d.version, 2);
        check_c_types(&d, 8, 128);
        check_c_functions(&d);
        // DWARF 2 frame bases are location lists (DW_FORM_data4).
        let p = func(&d, "process");
        assert_eq!(
            p.params[0].location,
            Location::Complex {
                what: "DW_OP_fbreg with a complex frame base".into()
            }
        );
    }

    #[test]
    fn gcc_o2_location_lists() {
        let d = load("c_gcc_dwarf5_O2.debug");
        assert!(!d.is_partial(), "{:?}", d.problems);
        // helper is inlined everywhere: no out-of-line copy.
        assert!(d.functions.iter().all(|f| f.name != "helper"));
        let main = func(&d, "main");
        assert_eq!((main.low, main.high), (0x1060, Some(0x10e8)));
        let p = func(&d, "process");
        assert_eq!(
            p.params[0].location,
            Location::Complex {
                what: "location list".into()
            }
        );
        // count: DW_OP_reg4 RSI.
        assert_eq!(
            p.params[1].location,
            Location::Register { name: "rsi".into() }
        );
    }

    #[test]
    fn clang_dwarf5_x86_64_aarch64_and_i386() {
        let d = load("c_clang_dwarf5_O0.debug");
        check_c_types(&d, 8, 128);
        check_c_functions(&d);
        // Frame base DW_OP_reg6 (rbp); n DW_OP_fbreg -8, count -12.
        let p = func(&d, "process");
        assert_eq!(p.params[0].location, frame("rbp", -8));
        assert_eq!(p.params[1].location, frame("rbp", -12));
        assert_eq!((p.low, p.high), (0x1130, Some(0x11a3)));

        let d = load("c_clang_aarch64_dwarf5.debug");
        check_c_types(&d, 8, 128);
        check_c_functions(&d);
        let p = func(&d, "process");
        assert_eq!((p.low, p.high), (0x2101b4, Some(0x210248)));
        // DW_OP_reg29 frame base; DW_OP_reg31 (sp) for sum_list.
        assert_eq!(p.params[0].location, frame("x29", -8));
        let s = func(&d, "sum_list");
        assert_eq!(s.params[0].location, frame("sp", 8));
        assert_eq!(s.locals[0].location, frame("sp", 4));

        let d = load("c_clang_i386_dwarf3.debug");
        assert_eq!(d.version, 3);
        check_c_types(&d, 4, 0x68);
        check_c_functions(&d);
        let p = func(&d, "process");
        assert_eq!(p.params[0].location, frame("ebp", 8));
        assert_eq!(p.params[1].location, frame("ebp", 12));
        assert_eq!(
            p.params[0].ty,
            Ty::Pointer {
                to: Box::new(named(DefKind::Typedef, "node_t")),
                size: 4,
                reference: false
            }
        );
        let s = func(&d, "sum_list");
        assert_eq!(s.locals[0].location, frame("ebp", -4));
    }

    fn check_cpp(d: &DebugInfo) {
        assert!(!d.is_partial(), "{:?}", d.problems);
        let rect = ty(d, DefKind::Struct, "geo::Rect");
        assert_eq!(rect.size, Some(32));
        assert_eq!(rect.fields[0].name, "__base_0");
        assert_eq!(rect.fields[0].ty, named(DefKind::Struct, "geo::Shape"));
        // tl at 0x0c, br at 0x14.
        assert_eq!(field(&rect, "tl").offset, 12);
        assert_eq!(field(&rect, "br").offset, 20);
        assert_eq!(field(&rect, "tl").ty, named(DefKind::Struct, "geo::Point"));
        let shape = ty(d, DefKind::Struct, "geo::Shape");
        assert_eq!(shape.size, Some(16));
        assert_eq!(field(&shape, "id").offset, 8);
        assert!(
            shape.fields.iter().all(|f| f.name != "count"),
            "static member skipped"
        );
        let kind = ty(d, DefKind::Enum, "geo::Kind");
        assert_eq!(kind.enumerators, vec![("A".into(), 1), ("B".into(), 250)]);
        assert_eq!(
            kind.target,
            Some(base("unsigned char", 1, Encoding::UnsignedChar))
        );
        let bits = ty(d, DefKind::Struct, "Bits");
        assert_eq!(field(&bits, "flag").bits, Some((0, 1)));
        assert_eq!(field(&bits, "mode").bits, Some((1, 3)));
        assert_eq!(field(&bits, "big").bits, Some((4, 33)));
        assert_eq!(field(&bits, "flag").ty, base("bool", 1, Encoding::Bool));
        ty(d, DefKind::Struct, "(anonymous namespace)::Hidden");
        assert!(
            d.types.iter().all(|t| !t.declaration_only),
            "declarations replaced by definitions"
        );
        let area = func(d, "geo::Rect::area");
        assert_eq!(area.linkage_name.as_deref(), Some("_ZNK3geo4Rect4areaEv"));
        assert_eq!(area.signature.ret, Some(base("double", 8, Encoding::Float)));
        assert_eq!(area.params[0].name, "this");
        let helper = func(d, "geo::detail::helper");
        assert!(helper.external);
        func(d, "geo::Shape::~Shape");
        func(d, "geo::Rect::Rect");
        func(d, "maxof<double>");
        let g = |n: &str| {
            d.globals
                .iter()
                .find(|g| g.name == n)
                .unwrap_or_else(|| panic!("no global {n}"))
        };
        assert_eq!(g("g_rect").ty, named(DefKind::Struct, "geo::Rect"));
        assert_eq!(
            g("ref_counter").ty,
            Ty::Pointer {
                to: Box::new(int()),
                size: 8,
                reference: true
            }
        );
        assert_eq!(
            g("g_null").ty,
            base("decltype(nullptr)", 8, Encoding::Unsigned)
        );
        assert!(matches!(g("g_pm").ty, Ty::Unknown { .. }));
        assert_eq!(
            g("(anonymous namespace)::hidden_obj").ty,
            named(DefKind::Struct, "(anonymous namespace)::Hidden")
        );
        let count = g("geo::Shape::count");
        assert_eq!(count.linkage_name.as_deref(), Some("_ZN3geo5Shape5countE"));
    }

    #[test]
    fn cpp_namespaces_classes_and_type_units() {
        let d = load("cpp_gcc_dwarf5_O0.debug");
        assert_eq!((d.units, d.version), (1, 5));
        check_cpp(&d);
        // DWARF 4 .debug_types (6 type units + 1 compile unit).
        let d = load("cpp_gcc_dwarf4_types.debug");
        assert_eq!((d.units, d.version), (7, 4));
        check_cpp(&d);
        // DWARF 5 type units in .debug_info, referenced by DW_FORM_ref_sig8.
        let d = load("cpp_clang_dwarf5_types.debug");
        assert_eq!((d.units, d.version), (5, 5));
        check_cpp(&d);
    }

    #[test]
    fn hot_cold_split_ranges() {
        // work: DW_AT_ranges [0x11f0, 0x1204) [0x10a4, 0x10ef) (the second
        // is work.cold) in .debug_ranges (DWARF 4) and .debug_rnglists
        // (DWARF 5); the entry is the first range listed.
        for n in ["ranges_gcc_dwarf4_O2.debug", "ranges_gcc_dwarf5_O2.debug"] {
            let d = load(n);
            assert!(!d.is_partial(), "{n}: {:?}", d.problems);
            let w = func(&d, "work");
            assert_eq!((w.low, w.high), (0x11f0, Some(0x1204)), "{n}");
            assert_eq!(w.params.len(), 2);
            let r = func(&d, "report");
            assert!(r.low != 0 && r.high.is_some());
        }
    }

    #[test]
    fn entries_of_code_and_data_the_linker_removed_have_no_address() {
        // tombs_gcc_O2_gc.so: ld.lld --gc-sections removed unused_scale and
        // unused_level, whose entries keep DW_AT_low_pc 0 and DW_OP_addr 0.
        let d = load("tombs_gcc_O2_gc.so");
        assert!(
            d.functions
                .iter()
                .all(|f| f.low != 0 && f.name != "unused_scale"),
            "{:?}",
            d.functions
        );
        assert!(
            d.globals
                .iter()
                .all(|g| g.address != 0 && g.name != "unused_level"),
            "{:?}",
            d.globals
        );
        // What the linker kept keeps its address.
        let kept = func(&d, "kept_sum");
        assert_eq!(kept.low, 0x1380);
        assert_eq!(kept.params.len(), 3);
        assert!(
            d.globals
                .iter()
                .any(|g| g.name == "kept_level" && g.address == 0x3448),
            "{:?}",
            d.globals
        );
    }

    #[test]
    fn a_function_whose_calling_convention_the_compiler_changed_is_a_copy() {
        // nocall_clang_O2.so: `skip` is DW_CC_nocall (its first parameter
        // was dropped); `use_skip` keeps its prototype.
        let d = load("nocall_clang_O2.so");
        assert!(func(&d, "skip").clone);
        assert_eq!(func(&d, "skip").params.len(), 3);
        assert!(!func(&d, "use_skip").clone);
    }

    #[test]
    fn entries_at_0_are_real_where_the_image_has_their_symbol_at_0() {
        // zero_text: .text at 0, first_mix at 0. zero_data: .data at 0,
        // second_count at 0.
        let d = load("zero_text");
        let first = func(&d, "first_mix");
        assert_eq!(first.low, 0);
        assert_eq!(first.params.len(), 2);
        assert_eq!(func(&d, "second_mix").low, 0x10);
        let d = load("zero_data");
        assert!(
            d.globals
                .iter()
                .any(|g| g.name == "second_count" && g.address == 0),
            "{:?}",
            d.globals
        );
        assert_eq!(func(&d, "first_mix").low, 0x10000);
        // Counter-case: without the image's symbols (stripped), 0 stays a
        // tombstone.
        let e = fixture("zero_data");
        let mut s = e.sections();
        assert!(
            s.at_zero
                .iter()
                .any(|z| z.name == "second_count" && !z.function)
        );
        s.at_zero = &[];
        let d = read(&s, e.le, e.arch(), &DebugLimits::default());
        assert!(
            d.globals.iter().all(|g| g.name != "second_count"),
            "{:?}",
            d.globals
        );
        assert!(
            d.globals
                .iter()
                .any(|g| g.name == "first_count" && g.address == 4)
        );
        assert!(fixture("tombs_gcc_O2_gc.so").at_zero.is_empty());
    }

    #[test]
    fn entries_at_0_of_removed_code_and_data_stay_tombstones_beside_a_section_at_0() {
        // zero_gc.c with --gc-sections: GNU ld writes 0 for dropped_mix,
        // dropped_step and dropped_total. zero_gc_text: .text at 0,
        // kept_mix at 0, kept_total at 0x3000.
        let names = |d: &DebugInfo| -> Vec<(String, u64)> {
            let mut out: Vec<(String, u64)> = d
                .functions
                .iter()
                .map(|f| (f.name.clone(), f.low))
                .chain(d.globals.iter().map(|g| (g.name.clone(), g.address)))
                .collect();
            out.sort();
            out
        };
        let d = load("zero_gc_text");
        assert_eq!(
            names(&d),
            [
                ("_start".to_owned(), 0x10),
                ("kept_mix".to_owned(), 0),
                ("kept_total".to_owned(), 0x3000)
            ],
            "{:?}",
            d.problems
        );
        assert_eq!(func(&d, "kept_mix").params.len(), 1);
        // zero_gc_data: .data at 0, kept_total at 0; no function is at 0.
        let d = load("zero_gc_data");
        assert_eq!(
            names(&d),
            [
                ("_start".to_owned(), 0x10010),
                ("kept_mix".to_owned(), 0x10000),
                ("kept_total".to_owned(), 0)
            ]
        );
        // zero_twin_text: two static functions named pick, the kept one
        // (zero_twin_a.c) at 0 and a removed one, also at 0. The symbol is
        // listed under zero_twin_a.c: that unit's entry is it. twin_use,
        // removed, has no symbol.
        let d = load("zero_twin_text");
        assert_eq!(
            names(&d),
            [("_start".to_owned(), 0x10), ("pick".to_owned(), 0)]
        );
        assert_eq!(func(&d, "pick").params.len(), 1);
        // zero_same_text: the same in two files of one basename
        // (one/zero_same.c, two/zero_same.c). GCC's STT_FILE symbols hold
        // basenames: which file's symbol it is is not known.
        let d = load("zero_same_text");
        assert_eq!(names(&d), [("_start".to_owned(), 0x10)]);
        // zero_dir_text: the kept static step at 0 is one/zero_dir.c's,
        // built without debug information; two/zero_dir.c's removed step
        // has an entry at 0, the only entry of the image. Both files'
        // STT_FILE symbols are zero_dir.c.
        let d = load("zero_dir_text");
        assert!(names(&d).is_empty(), "{:?}", names(&d));
        // zero_local_text and zero_local_data: a kept static scale (tally)
        // of a file without debug information at 0, and a removed static of
        // its name with an entry, also at 0, in another file: the symbol is
        // listed under the other file, and the entry is not its.
        for name in ["zero_local_text", "zero_local_data"] {
            let d = load(name);
            assert!(
                !d.functions.iter().any(|f| f.name == "scale"),
                "{name}: {:?}",
                names(&d)
            );
            assert!(!d.globals.iter().any(|g| g.name == "tally"), "{name}");
        }
        // zero_global_text: a kept global fetch at 0 of a file without
        // debug information, and a removed static C++ fetch with an entry:
        // an entry that is not external is not a global symbol's.
        let d = load("zero_global_text");
        assert!(
            !d.functions.iter().any(|f| f.name == "fetch"),
            "{:?}",
            names(&d)
        );
        // zero_api.so: a shared library with .text at 0; api_mix, at 0, is
        // listed in .symtab and .dynsym, one symbol.
        let d = load("zero_api.so");
        assert_eq!(func(&d, "api_mix").low, 0);
        assert_eq!(func(&d, "api_mix").params.len(), 1);
    }

    #[test]
    fn a_definition_past_the_member_cap_is_marked_cut() {
        // cut_gcc_O2.so: long_enum has 4,100 constants.
        let d = load("cut_gcc_O2.so");
        let long = ty(&d, DefKind::Enum, "long_enum");
        assert_eq!(long.enumerators.len(), MAX_MEMBERS);
        assert!(long.members_cut);
        assert_eq!(
            long.enumerators[4095],
            ("long_enum_4095".to_owned(), 4095 * 3)
        );
        let short = ty(&load("cut_short_gcc_O2.so"), DefKind::Enum, "long_enum");
        assert_eq!(short.enumerators.len(), 2);
        assert!(!short.members_cut);
    }

    #[test]
    fn registers() {
        assert_eq!(register_name(Arch::X86_64, 5), Some("rdi"));
        assert_eq!(register_name(Arch::X86_64, 16), Some("rip"));
        assert_eq!(register_name(Arch::X86_64, 32), Some("xmm15"));
        assert_eq!(register_name(Arch::X86_64, 33), None);
        assert_eq!(register_name(Arch::X86, 1), Some("ecx"));
        assert_eq!(register_name(Arch::X86, 7), Some("edi"));
        assert_eq!(register_name(Arch::Aarch64, 29), Some("x29"));
        assert_eq!(register_name(Arch::Aarch64, 31), Some("sp"));
        assert_eq!(register_name(Arch::Aarch64, 95), Some("v31"));
        assert_eq!(register_name(Arch::Aarch64, 32), None);
        assert_eq!(register_name(Arch::Arm, 15), Some("r15"));
        assert_eq!(register_name(Arch::Other, 0), None);
    }

    #[test]
    fn leb128() {
        let u = |b: &[u8]| Rd::new(b, 0, true).uleb();
        let s = |b: &[u8]| Rd::new(b, 0, true).sleb();
        assert_eq!(u(&[0x7f]), Ok(127));
        assert_eq!(u(&[0xe5, 0x8e, 0x26]), Ok(624485));
        assert_eq!(
            u(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01]),
            Ok(u64::MAX)
        );
        assert!(u(&[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x02]).is_err());
        assert!(u(&[0x80; 11]).is_err());
        assert!(u(&[0x80, 0x80]).is_err());
        assert_eq!(s(&[0x7f]), Ok(-1));
        assert_eq!(s(&[0xc0, 0xbb, 0x78]), Ok(-123456));
        assert_eq!(
            s(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x7f]),
            Ok(i64::MIN)
        );
        assert!(s(&[0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x80, 0x10]).is_err());
    }

    // -----------------------------------------------------------------------
    // Synthetic and malformed input

    fn leb(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }

    /// Abbreviations used by the synthetic units (codes 1..).
    fn abbrevs() -> Vec<u8> {
        let table: &[(u64, u16, bool, &[(u16, u16)])] = &[
            (1, tag::COMPILE_UNIT, true, &[(at::NAME, form::STRING)]),
            (
                2,
                tag::BASE_TYPE,
                false,
                &[
                    (at::NAME, form::STRING),
                    (at::BYTE_SIZE, form::DATA1),
                    (at::ENCODING, form::DATA1),
                ],
            ),
            (3, tag::POINTER_TYPE, false, &[(at::TYPE, form::REF4)]),
            (
                4,
                tag::STRUCTURE_TYPE,
                true,
                &[(at::NAME, form::STRING), (at::BYTE_SIZE, form::DATA1)],
            ),
            (
                5,
                tag::MEMBER,
                false,
                &[
                    (at::NAME, form::STRING),
                    (at::TYPE, form::REF4),
                    (at::DATA_MEMBER_LOCATION, form::DATA1),
                ],
            ),
            (
                6,
                tag::TYPEDEF,
                false,
                &[(at::NAME, form::STRING), (at::TYPE, form::REF4)],
            ),
            (
                7,
                tag::SUBPROGRAM,
                true,
                &[
                    (at::NAME, form::STRING),
                    (at::LOW_PC, form::ADDR),
                    (at::HIGH_PC, form::DATA4),
                    (at::TYPE, form::REF4),
                    (at::FRAME_BASE, form::EXPRLOC),
                ],
            ),
            (
                8,
                tag::FORMAL_PARAMETER,
                false,
                &[
                    (at::NAME, form::STRING),
                    (at::TYPE, form::REF4),
                    (at::LOCATION, form::EXPRLOC),
                ],
            ),
            (9, tag::LEXICAL_BLOCK, true, &[]),
            (
                10,
                tag::VARIABLE,
                false,
                &[
                    (at::NAME, form::STRING),
                    (at::TYPE, form::REF4),
                    (at::LOCATION, form::EXPRLOC),
                ],
            ),
            (11, tag::CONST_TYPE, false, &[(at::TYPE, form::REF4)]),
            (12, tag::ARRAY_TYPE, true, &[(at::TYPE, form::REF4)]),
            (13, tag::SUBRANGE_TYPE, false, &[(at::COUNT, form::UDATA)]),
            (14, tag::SUBROUTINE_TYPE, true, &[(at::TYPE, form::REF4)]),
            (15, tag::FORMAL_PARAMETER, false, &[(at::TYPE, form::REF4)]),
        ];
        let mut out = Vec::new();
        for (code, tg, ch, attrs) in table {
            leb(*code, &mut out);
            leb(*tg as u64, &mut out);
            out.push(*ch as u8);
            for (n, f) in *attrs {
                leb(*n as u64, &mut out);
                leb(*f as u64, &mut out);
            }
            out.extend([0, 0]);
        }
        out.push(0);
        out
    }

    /// A DWARF 4, 32-bit, 8-byte-address unit around `body` (DIEs after
    /// the 11-byte header).
    fn unit(body: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend(((7 + body.len()) as u32).to_le_bytes());
        out.extend(4u16.to_le_bytes());
        out.extend(0u32.to_le_bytes());
        out.push(8);
        out.extend(body);
        out
    }

    fn s(text: &str, out: &mut Vec<u8>) {
        out.extend(text.as_bytes());
        out.push(0);
    }

    fn r4(off: u32, out: &mut Vec<u8>) {
        out.extend(off.to_le_bytes());
    }

    fn read_synthetic(info: &[u8], abbrev: &[u8], limits: &DebugLimits) -> DebugInfo {
        let sec = Sections {
            info: Some(info),
            abbrev: Some(abbrev),
            ..Default::default()
        };
        read(&sec, true, Arch::X86_64, limits)
    }

    /// A small valid unit: int, a struct with a pointer to itself, a
    /// function with a parameter, a local in a block and a static local.
    fn small_unit() -> Vec<u8> {
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        let int_off = 11 + b.len() as u32;
        b.push(2);
        s("int", &mut b);
        b.extend([4, 5]);
        let st_off = 11 + b.len() as u32;
        b.push(4);
        s("S", &mut b);
        b.push(16);
        b.push(5);
        s("next", &mut b);
        let ptr_field = b.len();
        r4(0, &mut b);
        b.push(0);
        b.push(5);
        s("v", &mut b);
        r4(int_off, &mut b);
        b.push(8);
        b.push(0);
        let ptr_off = 11 + b.len() as u32;
        b[ptr_field..ptr_field + 4].copy_from_slice(&ptr_off.to_le_bytes());
        b.push(3);
        r4(st_off, &mut b);
        b.push(7);
        s("f", &mut b);
        b.extend(0x1000u64.to_le_bytes());
        b.extend(0x20u32.to_le_bytes());
        r4(int_off, &mut b);
        b.extend([1, 0x56]); // DW_OP_reg6 (rbp)
        b.push(8);
        s("p", &mut b);
        r4(ptr_off, &mut b);
        b.extend([2, 0x91, 0x70]); // DW_OP_fbreg -16
        b.push(9);
        b.push(10);
        s("x", &mut b);
        r4(int_off, &mut b);
        b.extend([2, 0x55, 0]); // two ops: complex
        b.push(0);
        b.push(10);
        s("st", &mut b);
        r4(int_off, &mut b);
        b.push(9);
        b.push(op::ADDR);
        b.extend(0x5000u64.to_le_bytes());
        b.push(0); // end of f
        b.push(0); // end of unit
        unit(&b)
    }

    /// Past the cap on different definitions of one name, a unit whose
    /// definition was dropped refers to an Unknown type, not to another
    /// unit's definition of the name.
    #[test]
    fn a_dropped_definition_leaves_its_unit_references_unknown() {
        let mut info = Vec::new();
        let units = MAX_DUPLICATE_DEFS + 2;
        for i in 0..units {
            let mut b = Vec::new();
            b.push(1);
            s("u.c", &mut b);
            let d_off = 11 + b.len() as u32;
            b.push(4);
            s("D", &mut b);
            b.push(i as u8 + 1); // a different size in each unit
            b.push(0); // no members
            b.push(6);
            s(&format!("T{i}"), &mut b);
            r4(d_off, &mut b);
            b.push(0);
            info.extend(unit(&b));
        }
        let d = read_synthetic(&info, &abbrevs(), &DebugLimits::default());
        let target = |i: usize| ty(&d, DefKind::Typedef, &format!("T{i}")).target.unwrap();
        assert_eq!(target(0), named(DefKind::Struct, "D"));
        let last = MAX_DUPLICATE_DEFS - 1;
        assert_eq!(
            target(last),
            named(DefKind::Struct, &format!("D#{MAX_DUPLICATE_DEFS}"))
        );
        for i in [MAX_DUPLICATE_DEFS, MAX_DUPLICATE_DEFS + 1] {
            assert!(
                matches!(target(i), Ty::Unknown { .. }),
                "T{i}: {:?}",
                target(i)
            );
        }
    }

    #[test]
    fn synthetic_unit() {
        let info = small_unit();
        let d = read_synthetic(&info, &abbrevs(), &DebugLimits::default());
        assert!(!d.is_partial(), "{:?}", d.problems);
        let st = ty(&d, DefKind::Struct, "S");
        assert_eq!(field(&st, "next").ty, ptr(named(DefKind::Struct, "S")));
        assert_eq!(field(&st, "v").offset, 8);
        let f = func(&d, "f");
        assert_eq!((f.low, f.high), (0x1000, Some(0x1020)));
        assert_eq!(f.params[0].location, frame("rbp", -16));
        assert_eq!(
            f.locals[0].location,
            Location::Complex {
                what: "DW_OP_reg expression".into()
            }
        );
        assert_eq!(f.locals[1].location, Location::Static { address: 0x5000 });
    }

    #[test]
    fn every_prefix_of_a_unit() {
        let info = small_unit();
        let ab = abbrevs();
        for n in 0..info.len() {
            let d = read_synthetic(&info[..n], &ab, &DebugLimits::default());
            if n > 0 {
                assert!(d.is_partial(), "prefix {n}");
            }
        }
        for n in 0..ab.len() {
            let _ = read_synthetic(&info, &ab[..n], &DebugLimits::default());
        }
        // Every prefix of every section of a real DWARF 5 file.
        let e = fixture("c_clang_dwarf5_O0.debug");
        let full = e.sections();
        let lim = DebugLimits::default();
        let info = full.info.unwrap();
        for n in (0..info.len()).step_by(3) {
            let _ = read(
                &Sections {
                    info: Some(&info[..n]),
                    ..full
                },
                true,
                Arch::X86_64,
                &lim,
            );
        }
        for (i, sec) in [
            full.abbrev,
            full.str_offsets,
            full.addr,
            full.rnglists,
            full.str,
        ]
        .iter()
        .enumerate()
        {
            let Some(b) = sec else { continue };
            for n in (0..b.len()).step_by(7) {
                let mut s = full;
                let cut = Some(&b[..n]);
                match i {
                    0 => s.abbrev = cut,
                    1 => s.str_offsets = cut,
                    2 => s.addr = cut,
                    3 => s.rnglists = cut,
                    _ => s.str = cut,
                }
                let _ = read(&s, true, Arch::X86_64, &lim);
            }
        }
    }

    #[test]
    fn self_referencing_types() {
        // const_type whose DW_AT_type is itself; pointer to itself; a
        // typedef to itself.
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        let c_off = 11 + b.len() as u32;
        b.push(11);
        r4(c_off, &mut b);
        let p_off = 11 + b.len() as u32;
        b.push(3);
        r4(p_off, &mut b);
        let t_off = 11 + b.len() as u32;
        b.push(6);
        s("T", &mut b);
        r4(t_off, &mut b);
        let a_off = 11 + b.len() as u32;
        b.push(12);
        r4(a_off, &mut b);
        b.push(13);
        leb(3, &mut b);
        b.push(0);
        for (name, off) in [
            ("c", c_off),
            ("p", p_off),
            ("t", t_off),
            ("a", a_off),
            ("bad", 0xffff),
        ] {
            b.push(10);
            s(name, &mut b);
            r4(off, &mut b);
            b.push(9);
            b.push(op::ADDR);
            b.extend(0x9000u64.to_le_bytes());
        }
        b.push(0);
        let info = unit(&b);
        let d = read_synthetic(&info, &abbrevs(), &DebugLimits::default());
        let g = |n: &str| d.globals.iter().find(|g| g.name == n).unwrap().ty.clone();
        assert!(matches!(g("c"), Ty::Qualified { .. }));
        assert!(matches!(g("p"), Ty::Pointer { .. }));
        assert_eq!(g("t"), named(DefKind::Typedef, "T"));
        assert!(matches!(
            ty(&d, DefKind::Typedef, "T").target,
            Some(Ty::Named { .. })
        ));
        assert!(matches!(g("a"), Ty::Array { .. }));
        assert!(matches!(g("bad"), Ty::Unknown { .. }));
    }

    #[test]
    fn shared_subtrees_do_not_blow_up() {
        // T0 = int (T1, T1, T1, T1), T1 = int (T2, ...), ... 30 levels: a
        // DAG of 30 DIEs that expands to 4^30 nodes.
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        let int_off = 11 + b.len() as u32;
        b.push(2);
        s("int", &mut b);
        b.extend([4, 5]);
        let levels = 30u32;
        // Each level: abbrev 14 + ref4 (5 bytes), 4 params (5 bytes each), null.
        let first = 11 + b.len() as u32;
        let size = 5 + 4 * 5 + 1;
        for i in 0..levels {
            b.push(14);
            r4(int_off, &mut b);
            let next = if i + 1 < levels {
                first + (i + 1) * size
            } else {
                int_off
            };
            for _ in 0..4 {
                b.push(15);
                r4(next, &mut b);
            }
            b.push(0);
        }
        b.push(10);
        s("g", &mut b);
        r4(first, &mut b);
        b.push(9);
        b.push(op::ADDR);
        b.extend(0x9000u64.to_le_bytes());
        b.push(0);
        let t = std::time::Instant::now();
        let d = read_synthetic(&unit(&b), &abbrevs(), &DebugLimits::default());
        assert!(t.elapsed().as_secs() < 5);
        let g = &d.globals[0];
        assert!(ty_nodes(&g.ty) <= 4 * MAX_TY_NODES, "{}", ty_nodes(&g.ty));
        assert!(format!("{:?}", g.ty).contains("type too large"));
    }

    #[test]
    fn deep_nesting_and_bad_headers() {
        let ab = abbrevs();
        // 300 nested lexical blocks inside a function.
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        b.push(7);
        s("f", &mut b);
        b.extend(0x1000u64.to_le_bytes());
        b.extend(4u32.to_le_bytes());
        r4(0, &mut b);
        b.extend([1, 0x56]);
        b.extend([9u8; 300]);
        b.extend([0u8; 302]);
        let d = read_synthetic(&unit(&b), &ab, &DebugLimits::default());
        assert_eq!(d.units_failed, 1);
        assert!(
            d.problems.iter().any(|p| p.contains("nesting")),
            "{:?}",
            d.problems
        );

        // Unit length past the end.
        let mut info = small_unit();
        info[0..4].copy_from_slice(&0x7fff_0000u32.to_le_bytes());
        let d = read_synthetic(&info, &ab, &DebugLimits::default());
        assert!(d.truncated && d.units_failed == 1);
        // Reserved length, 64-bit length past the end, bad version, bad address size.
        for patch in [
            vec![0xf0, 0xff, 0xff, 0xff],
            vec![
                0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f,
            ],
        ] {
            let mut info = small_unit();
            info[..patch.len()].copy_from_slice(&patch);
            let d = read_synthetic(&info, &ab, &DebugLimits::default());
            assert!(d.is_partial());
        }
        let mut info = small_unit();
        info[4] = 9;
        let mut two = info.clone();
        two.extend(small_unit());
        let d = read_synthetic(&two, &ab, &DebugLimits::default());
        assert_eq!(
            (d.units, d.units_failed),
            (1, 1),
            "bad version skipped, next unit read"
        );
        assert_eq!(d.functions.len(), 1);
        let mut info = small_unit();
        info[10] = 3;
        assert_eq!(
            read_synthetic(&info, &ab, &DebugLimits::default()).units_failed,
            1
        );

        // Unknown abbreviation code, and a huge LEB128 code.
        let mut info = small_unit();
        info[11] = 0x7e;
        let d = read_synthetic(&info, &ab, &DebugLimits::default());
        assert_eq!(d.units_failed, 1);
        let mut body = vec![0x80u8; 12];
        body.push(1);
        let d = read_synthetic(&unit(&body), &ab, &DebugLimits::default());
        assert_eq!(d.units_failed, 1);
        // Abbreviation offset past the end.
        let mut info = small_unit();
        info[6..10].copy_from_slice(&0x1000u32.to_le_bytes());
        assert_eq!(
            read_synthetic(&info, &ab, &DebugLimits::default()).units_failed,
            1
        );
        // An abbreviation with too many attributes.
        let mut big = vec![1u8, 0x11, 1];
        for _ in 0..300 {
            big.extend([3, 8]);
        }
        big.extend([0, 0, 0]);
        assert_eq!(
            read_synthetic(&small_unit(), &big, &DebugLimits::default()).units_failed,
            1
        );
        // Missing sections.
        let d = read(
            &Sections::default(),
            true,
            Arch::X86_64,
            &DebugLimits::default(),
        );
        assert!(d.is_partial());
    }

    #[test]
    fn limits_are_honoured() {
        let lim = DebugLimits {
            max_items: 3,
            ..DebugLimits::default()
        };
        let d = load_with("c_gcc_dwarf4_O0.elf", &lim);
        assert!(d.truncated);
        assert!(d.types.len() + d.functions.len() + d.globals.len() <= 3);
        let lim = DebugLimits {
            max_records: 50,
            ..DebugLimits::default()
        };
        let d = load_with("c_gcc_dwarf4_O0.elf", &lim);
        assert!(d.truncated);
        let lim = DebugLimits {
            max_variables_per_function: 1,
            ..DebugLimits::default()
        };
        let d = load_with("c_gcc_dwarf4_O0.elf", &lim);
        assert!(
            d.functions
                .iter()
                .all(|f| f.params.len() + f.locals.len() <= 1)
        );
        assert!(d.problem_count > 0);
        let lim = DebugLimits {
            max_section_bytes: 100,
            ..DebugLimits::default()
        };
        let d = load_with("c_gcc_dwarf4_O0.elf", &lim);
        assert!(d.truncated);
    }

    fn load_with(name: &str, lim: &DebugLimits) -> DebugInfo {
        let e = fixture(name);
        read(&e.sections(), e.le, e.arch(), lim)
    }

    /// What bytes of the frame a location gives a variable (DWARF 5, 2.6):
    /// a memory location in the frame, no value and no place found through
    /// a pointer; of a list, those of every entry.
    #[test]
    fn places_in_the_frame_of_locations() {
        let unit = |version| Unit {
            sect: SECT_INFO,
            off: 0,
            end: 0,
            die_start: 0,
            version,
            unit_type: 1,
            addr_size: 8,
            dwarf64: false,
            abbrev: 0,
            str_offsets_base: None,
            addr_base: None,
            rnglists_base: None,
            loclists_base: Some(4),
            base_addr: None,
            type_die: None,
            signature: None,
            ok: true,
        };
        let reader = |loc: Option<&'static [u8]>, loclists: Option<&'static [u8]>| Reader {
            s: Sections {
                loc,
                loclists,
                ..Default::default()
            },
            le: true,
            arch: Arch::X86_64,
            units: Vec::new(),
            by_sect: [Vec::new(), Vec::new()],
            tables: Vec::new(),
            sigs: HashMap::new(),
            names_cut: RefCell::new(HashSet::new()),
            list_bytes: Cell::new(usize::MAX),
        };
        let at = |base: &str, offset, bytes| {
            let base = base.to_owned();
            (Location::Frame { base, offset }, bytes)
        };
        let places = |expression: &[u8]| {
            let mut pieces = Vec::new();
            let (rd, unit) = (reader(None, None), unit(5));
            expression_pieces(&rd, &unit, expression, &FrameBase::Cfa, &mut pieces).map(|()| pieces)
        };
        // DW_OP_fbreg -48, and 8 bytes past it.
        assert_eq!(places(&[0x91, 0x50]), Some(vec![at("cfa", -48, None)]));
        assert_eq!(
            places(&[0x91, 0x50, 0x23, 8]),
            Some(vec![at("cfa", -40, None)])
        );
        // Two pieces: 8 bytes in a register, 4 at DW_OP_breg7 (rsp) 16.
        assert_eq!(
            places(&[0x50, 0x93, 8, 0x77, 16, 0x93, 4]),
            Some(vec![at("rsp", 16, Some(4))])
        );
        // The address itself is the value; memory it points to; memory
        // through DW_OP_breg3 (rbx) and through what rdi was at entry.
        for none in [
            &[0x91, 0x50, 0x9f][..],
            &[0x91, 0x50, 0x06],
            &[0x73, 8],
            &[0xa3, 1, 0x55],
            &[0x55],
            &[],
        ] {
            assert_eq!(places(none), Some(Vec::new()), "{none:x?}");
        }
        // The frame's address plus a register; an unknown operation.
        assert_eq!(places(&[0x91, 0x50, 0x73, 0, 0x22]), None);
        assert_eq!(places(&[0xe8]), None);

        let listed = |rd: &Reader, version, val| {
            let form = form::SEC_OFFSET;
            let name = at::LOCATION;
            frame_pieces(
                rd,
                &unit(version),
                &[Attr { name, form, val }],
                &FrameBase::Cfa,
            )
        };
        let both = Some(vec![at("cfa", -48, None), at("cfa", -32, None)]);
        // .debug_loc: addresses 1..2 and 2..3, then the end.
        const LOC: &[u8] = &[
            1, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0x91, 0x50, //
            2, 0, 0, 0, 0, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 2, 0, 0x91, 0x60, //
            0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
        ];
        assert_eq!(listed(&reader(Some(LOC), None), 4, Val::SecOff(0)), both);
        assert_eq!(
            listed(&reader(Some(&LOC[..50]), None), 4, Val::SecOff(0)),
            None
        );
        assert_eq!(listed(&reader(None, None), 4, Val::SecOff(0)), None);
        // .debug_loclists: a table of one offset at 4, a list at 8 with a
        // base address, an offset pair and a start with a length.
        const LISTS: &[u8] = &[
            0, 0, 0, 0, 4, 0, 0, 0, 6, 0, 16, 0, 0, 0, 0, 0, 0, 4, 1, 2, 2, 0x91, 0x50, 8, 2, 16,
            0, 0, 0, 0, 0, 0, 1, 2, 0x91, 0x60, 0,
        ];
        let rd = reader(None, Some(LISTS));
        assert_eq!(listed(&rd, 5, Val::LocX(0)), both);
        assert_eq!(listed(&rd, 5, Val::SecOff(8)), both);

        // One list of many variables is read a bounded number of times.
        let rd = reader(Some(LOC), None);
        rd.list_bytes.set(list_budget(&rd.s));
        let read = (0..100).filter(|_| listed(&rd, 4, Val::SecOff(0)) == both);
        let read = read.count();
        assert!((2..=2 * MAX_LIST_READS).contains(&read), "{read}");
        // More places than one variable is followed through.
        let long: Vec<u8> = (0..=MAX_FRAME_PIECES)
            .flat_map(|k| [0x91, 0x80 | (k & 0x7f) as u8, (k >> 7) as u8, 0x93, 1])
            .collect();
        assert_eq!(places(&long), None);
        let places = places(&long[..5 * MAX_FRAME_PIECES]).unwrap();
        assert_eq!(places.len(), MAX_FRAME_PIECES);
    }

    /// The options GCC records, `-gno-record-gcc-switches`, a link-time unit,
    /// and compilers that say none.
    #[test]
    fn a_producer_says_how_the_frame_is_laid_out() {
        let cxx = |options: &str| sharing(format!("GNU C++17 13.3.0 {options}").as_bytes());
        for off in [
            "-g -O0 -fno-stack-protector",
            "-g -fno-stack-protector",
            "-g -O2 -O0 -fstack-protector-strong -fno-stack-protector",
        ] {
            assert_eq!(cxx(off), Sharing::Unoptimized, "{off}");
        }
        for on in [
            "-mtune=generic -g -O0 -fPIC",
            "-mtune=generic -g",
            "-g -O0 -fstack-protector-strong",
            "-g -O0 -fno-stack-protector -fstack-protector",
            "-g -O0 -fhardened",
            "-g -O0 -fno-stack-protector -fhardened",
            "-g -O0 -fno-stack-protector -fsanitize=address",
            "-g -O0 -fno-stack-protector -fno-omit-frame-pointer",
        ] {
            assert_eq!(cxx(on), Sharing::Objects, "{on}");
        }
        for optimized in ["-g -O0 -O2", "-g -O", "-g -Og", "-g -Os", "-g -O0 -flto"] {
            assert_eq!(cxx(optimized), Sharing::Blocks, "{optimized}");
        }
        for unknown in [
            "",
            "GNU C++17 13.3.0",
            "GNU GIMPLE 13.3.0 -mtune=generic -g -O0",
            "clang version 18.1.3",
        ] {
            assert_eq!(sharing(unknown.as_bytes()), Sharing::Blocks, "{unknown}");
        }
    }

    /// Six functions of 21 variables which all name one list of 100 places
    /// (`long_list.py`): it is read for the first of them, and the others
    /// do not say what they hold.
    #[test]
    fn a_list_of_many_variables_is_read_a_few_times() {
        // An entry: two addresses, a length and DW_OP_fbreg with two bytes.
        const ENTRY: usize = 8 + 8 + 2 + 3;
        let file = fixture("long_list.so");
        let lists = file.sections().loc.unwrap().len();
        let d = load("long_list.so");
        // G++ writes the entry of the last function first.
        let held = |name: &str| &func(&d, name).held;
        assert!(!held("f5").vars.is_empty());
        assert!(held("f0").vars.is_empty() && held("f0").lost);
        let names = ["f0", "f1", "f2", "f3", "f4", "f5"];
        let places: usize = names.iter().map(|name| held(name).vars.len()).sum();
        assert!(places <= MAX_LIST_READS * lists / ENTRY, "{places}");
    }

    /// `first` of a block and `other` of a function inlined after it, which
    /// g++ puts at one place (`shared.cpp`).
    #[test]
    fn inlined_locals_hold_their_bytes_of_the_frame() {
        let d = load("../../typed_frame/shared_o2.so");
        let f = func(&d, "r_type");
        assert!(!f.held.lost);
        let place = |vars: Vec<&Variable>, name: &str| {
            let var = vars.into_iter().find(|var| var.name == name);
            var.unwrap_or_else(|| panic!("{name}")).location.clone()
        };
        let first = place(f.locals.iter().collect(), "first");
        assert!(matches!(first, Location::Frame { .. }), "{first:?}");
        let held = f.held.vars.iter().map(|held| &held.var).collect();
        assert_eq!(place(held, "other"), first);
    }

    #[test]
    fn random_mutations_never_panic() {
        let mut state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        let lim = DebugLimits {
            max_records: 200_000,
            ..DebugLimits::default()
        };
        for name in [
            "c_clang_dwarf5_O0.debug",
            "cpp_gcc_dwarf4_types.debug",
            "c_gcc_dwarf5_O2.debug",
            "cpp_clang_dwarf5_types.debug",
        ] {
            let e = fixture(name);
            let base = e.sections();
            let info0 = base.info.unwrap().to_vec();
            let abbrev0 = base.abbrev.unwrap().to_vec();
            let types0 = base.types.map(|t| t.to_vec());
            for i in 0..1500 {
                let mut info = info0.clone();
                let mut abbrev = abbrev0.clone();
                let mut types = types0.clone();
                let flips = 1 + (next() % 8) as usize;
                for _ in 0..flips {
                    let r = next();
                    let target = match (r >> 60) % 4 {
                        0 => &mut abbrev,
                        1 if types.is_some() => types.as_mut().unwrap(),
                        _ => &mut info,
                    };
                    if target.is_empty() {
                        continue;
                    }
                    let at = (r as usize >> 8) % target.len();
                    target[at] = match r % 4 {
                        0 => 0xff,
                        1 => 0,
                        _ => (r >> 32) as u8,
                    };
                }
                let s = Sections {
                    info: Some(&info),
                    abbrev: Some(&abbrev),
                    types: types.as_deref(),
                    ..base
                };
                let d = read(&s, e.le, e.arch(), &lim);
                assert!(
                    d.problems.len() <= crate::types::model::MAX_PROBLEMS,
                    "{name} mutation {i}"
                );
            }
        }
    }

    /// Every fixture reads completely; with `--nocapture` this prints what
    /// was read, for comparing with `llvm-dwarfdump`.
    #[test]
    fn every_fixture_reads_completely() {
        for n in ALL {
            let d = load(n);
            assert!(!d.is_partial() && d.units > 0, "{n}: {:?}", d.problems);
            println!(
                "== {n}: v{} units {} failed {} problems {:?} truncated {}",
                d.version, d.units, d.units_failed, d.problems, d.truncated
            );
            for t in &d.types {
                println!(
                    "  type {:?} {} size {:?} align {:?} decl {} anon {} target {:?}",
                    t.kind, t.name, t.size, t.align, t.declaration_only, t.anonymous, t.target
                );
                for f in &t.fields {
                    println!("    {} @{} {:?} : {:?}", f.name, f.offset, f.bits, f.ty);
                }
                if !t.enumerators.is_empty() {
                    println!("    enumerators {:?}", t.enumerators);
                }
            }
            for f in &d.functions {
                println!(
                    "  fn {} ({:?}) {:#x}..{:x?} ext {} ret {:?} variadic {} cc {:?}",
                    f.name,
                    f.linkage_name,
                    f.low,
                    f.high,
                    f.external,
                    f.signature.ret,
                    f.signature.variadic,
                    f.signature.calling_convention
                );
                for v in &f.params {
                    println!("    param {} {:?} : {:?}", v.name, v.location, v.ty);
                }
                for v in &f.locals {
                    println!("    local {} {:?} : {:?}", v.name, v.location, v.ty);
                }
            }
            for g in &d.globals {
                println!(
                    "  global {} ({:?}) {:#x} : {:?}",
                    g.name, g.linkage_name, g.address, g.ty
                );
            }
        }
    }

    // ---- security review 2026-12-02 ----

    /// `abbrevs()` plus 16: a structure type with no attributes and no
    /// children (a one-byte DIE).
    fn abbrevs_with_bare_struct() -> Vec<u8> {
        let mut out = abbrevs();
        assert_eq!(out.pop(), Some(0));
        leb(16, &mut out);
        leb(tag::STRUCTURE_TYPE as u64, &mut out);
        out.extend([0, 0, 0]);
        out.push(0);
        out
    }

    /// Security review H8: a unit of one-byte, attribute-less structure
    /// DIEs. Each became a raw definition held until the unit was resolved,
    /// bounded only by the DIE limit (50 million, about 136 bytes each).
    /// The unit is now cut at the item limit (at least 65,536) and the
    /// result says so; the next unit is still read.
    #[test]
    fn one_byte_definition_dies_stop_at_the_unit_item_bound() {
        let ab = abbrevs_with_bare_struct();
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        b.extend(vec![16u8; 100_000]);
        b.push(0);
        let info = unit(&b);
        let lim = DebugLimits {
            max_items: 1000,
            ..DebugLimits::default()
        };
        let d = read_synthetic(&info, &ab, &lim);
        assert!(d.truncated);
        assert!(
            d.problems
                .iter()
                .any(|p| p
                    .contains("more than 65536 definitions, functions and globals in one unit")),
            "{:?}",
            d.problems
        );
        // Identical anonymous definitions merge into one when resolved.
        assert!(d.types.len() <= 1000, "{}", d.types.len());

        // A unit under the bound is not cut by it.
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        b.extend(vec![16u8; 60_000]);
        b.push(0);
        let d = read_synthetic(&unit(&b), &ab, &DebugLimits::default());
        assert!(!d.truncated, "{:?}", d.problems);
        assert!(
            !d.problems.iter().any(|p| p.contains("in one unit")),
            "{:?}",
            d.problems
        );
    }

    /// Security review M7: a type whose expansion was cut is not memoised,
    /// so each reference expands it again; an array type also walks its
    /// children every time (up to 4,096, and 65,536 skipped descendants).
    /// 3,000 globals of one array type with 4,000 children and an element
    /// type nested too deep: 12 million DIE parses for a 60 KB unit before
    /// the walk was charged to the unit's type budget. Now the budget ends
    /// the expansion and the result says so.
    #[test]
    fn child_walks_of_cut_types_are_charged_to_the_unit_budget() {
        let ab = abbrevs_with_bare_struct();
        let mut b = Vec::new();
        b.push(1);
        s("t.c", &mut b);
        let int_off = 11 + b.len() as u32;
        b.push(2);
        s("int", &mut b);
        b.extend([4, 5]);
        // 40 const qualifiers in a chain: deeper than MAX_TYPE_DEPTH.
        let chain = 11 + b.len() as u32;
        for i in 0..40u32 {
            b.push(11);
            r4(
                if i + 1 < 40 {
                    chain + (i + 1) * 5
                } else {
                    int_off
                },
                &mut b,
            );
        }
        let array = 11 + b.len() as u32;
        b.push(12);
        r4(chain, &mut b);
        b.extend(vec![16u8; 4000]);
        b.push(0);
        let globals = 3000u64;
        for i in 0..globals {
            b.push(10);
            s(&format!("g{i}"), &mut b);
            r4(array, &mut b);
            b.push(9);
            b.push(op::ADDR);
            b.extend((0x9000 + i * 8).to_le_bytes());
        }
        b.push(0);
        let info = unit(&b);
        let budget = info.len() * 16 + (1 << 16);
        let t = std::time::Instant::now();
        let d = read_synthetic(&info, &ab, &DebugLimits::default());
        assert!(t.elapsed().as_secs() < 20, "{:?}", t.elapsed());
        assert_eq!(d.globals.len(), globals as usize);
        assert!(
            d.problems
                .iter()
                .any(|p| p.contains("type node bound of a unit")),
            "{:?}",
            d.problems
        );
        // Each expansion costs the 4,000 children and the chain; the budget
        // allows this many before later globals are `type too large`.
        let expanded = d
            .globals
            .iter()
            .filter(|g| !format!("{:?}", g.ty).contains("type too large"))
            .count();
        assert!(
            (1..=budget / 4000 + 1).contains(&expanded),
            "{expanded} expansions inside a budget of {budget}"
        );
    }
}
