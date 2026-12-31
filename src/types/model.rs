//! The neutral type model shared by the C declaration parser, the DWARF and
//! PDB readers and the store.
//!
//! This module depends only on `std`, so each producer can be tested on its
//! own. Every producer bounds what it builds with the limits below; a value
//! that would exceed one is cut and the cut is reported as a problem.

use std::collections::BTreeMap;

/// Nesting of one type expression (pointer to array of pointer ...).
pub const MAX_TYPE_DEPTH: usize = 32;
/// Fields of one struct or union, enumerators of one enum, parameters of one
/// function type.
pub const MAX_MEMBERS: usize = 4096;
/// Bytes of one identifier.
pub const MAX_NAME_BYTES: usize = 256;
/// Bytes of a type, function or global name a debug-information reader
/// keeps ([`debug_name`]): C++ template instances often pass
/// [`MAX_NAME_BYTES`]. A type's name is its annotation key, with room for
/// a `#N` suffix.
pub const MAX_DEBUG_NAME_BYTES: usize = crate::annotations::MAX_KEY_BYTES - 16;
/// The end of a cut name: `…` and 16 hex digits.
const CUT_MARK_BYTES: usize = '…'.len_utf8() + 16;

/// A name read from debug information or an import file: the lossy UTF-8
/// of `raw`, or, when that passes [`MAX_DEBUG_NAME_BYTES`], its start, `…`
/// and 16 hex digits of the SHA-256 of all of `raw`, so two long names stay
/// two names. Only the start is decoded; all of it is hashed. The second
/// value, for a cut name, is its hash: the same for every cut of one name.
pub fn debug_name(raw: &[u8]) -> (String, Option<u64>) {
    let mut name = DebugName::default();
    name.push(raw);
    name.finish()
}

/// Cuts `name` to [`MAX_DEBUG_NAME_BYTES`] as [`debug_name`] does, the
/// hash taken over all of `name` (a name joined from parts, each whole or
/// already cut with the hash of all of itself); its hash if it was cut.
pub fn cut_debug_name(name: &mut String) -> Option<u64> {
    if name.len() <= MAX_DEBUG_NAME_BYTES {
        return None;
    }
    let (cut, hash) = debug_name(name.as_bytes());
    *name = cut;
    hash
}

/// [`debug_name`] of bytes read a piece at a time: the start is kept, all
/// of them are hashed.
#[derive(Default)]
pub struct DebugName {
    start: Vec<u8>,
    len: usize,
    hasher: sha2::Sha256,
}

impl DebugName {
    pub fn push(&mut self, bytes: &[u8]) {
        use sha2::Digest;
        let room = (MAX_DEBUG_NAME_BYTES * 4).saturating_sub(self.start.len());
        self.start
            .extend_from_slice(&bytes[..bytes.len().min(room)]);
        self.len = self.len.saturating_add(bytes.len());
        self.hasher.update(bytes);
    }

    pub fn finish(self) -> (String, Option<u64>) {
        use sha2::Digest;
        let mut name = String::from_utf8_lossy(&self.start).into_owned();
        if self.start.len() == self.len && name.len() <= MAX_DEBUG_NAME_BYTES {
            return (name, None);
        }
        let digest = self.hasher.finalize();
        let mut keep = MAX_DEBUG_NAME_BYTES - CUT_MARK_BYTES;
        while keep > 0 && !name.is_char_boundary(keep) {
            keep -= 1;
        }
        name.truncate(keep.min(name.len()));
        name.push('…');
        for byte in &digest[..8] {
            name.push_str(&format!("{byte:02x}"));
        }
        let mut hash = [0u8; 8];
        hash.copy_from_slice(&digest[..8]);
        (name, Some(u64::from_be_bytes(hash)))
    }
}
/// Problems kept per result; later ones are only counted.
pub const MAX_PROBLEMS: usize = 256;

/// The target conventions that fix sizes and alignment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Abi {
    /// A short label: `sysv-x86_64`, `win64`, `aapcs64`, `win32-x86`,
    /// `sysv-i386`, `aapcs32`, `apple-arm64`.
    pub name: &'static str,
    pub pointer_size: u32,
    /// 8 under LP64, 4 under LLP64 (Windows) and ILP32.
    pub long_size: u32,
    /// Size and alignment of `long double`.
    pub long_double: (u32, u32),
    /// Alignment of 8-byte integers and doubles (4 on i386 System V).
    pub align_8: u32,
    /// `wchar_t` size: 2 on Windows, 4 elsewhere.
    pub wchar_size: u32,
    pub big_endian: bool,
}

impl Abi {
    pub const SYSV_X86_64: Abi = Abi {
        name: "sysv-x86_64",
        pointer_size: 8,
        long_size: 8,
        long_double: (16, 16),
        align_8: 8,
        wchar_size: 4,
        big_endian: false,
    };
    pub const WIN64: Abi = Abi {
        name: "win64",
        pointer_size: 8,
        long_size: 4,
        long_double: (8, 8),
        align_8: 8,
        wchar_size: 2,
        big_endian: false,
    };
    pub const AAPCS64: Abi = Abi {
        name: "aapcs64",
        pointer_size: 8,
        long_size: 8,
        long_double: (16, 16),
        align_8: 8,
        wchar_size: 4,
        big_endian: false,
    };
    pub const APPLE_ARM64: Abi = Abi {
        name: "apple-arm64",
        pointer_size: 8,
        long_size: 8,
        long_double: (8, 8),
        align_8: 8,
        wchar_size: 4,
        big_endian: false,
    };
    pub const WIN32_X86: Abi = Abi {
        name: "win32-x86",
        pointer_size: 4,
        long_size: 4,
        long_double: (8, 8),
        align_8: 8,
        wchar_size: 2,
        big_endian: false,
    };
    pub const SYSV_I386: Abi = Abi {
        name: "sysv-i386",
        pointer_size: 4,
        long_size: 4,
        long_double: (12, 4),
        align_8: 4,
        wchar_size: 4,
        big_endian: false,
    };
    pub const AAPCS32: Abi = Abi {
        name: "aapcs32",
        pointer_size: 4,
        long_size: 4,
        long_double: (8, 8),
        align_8: 8,
        wchar_size: 4,
        big_endian: false,
    };
}

/// What kind of named definition.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DefKind {
    Struct,
    Union,
    Enum,
    Typedef,
}

impl DefKind {
    /// The C keyword (`typedef` for typedefs).
    pub fn keyword(self) -> &'static str {
        match self {
            DefKind::Struct => "struct",
            DefKind::Union => "union",
            DefKind::Enum => "enum",
            DefKind::Typedef => "typedef",
        }
    }
}

/// How a base type's bits are read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Encoding {
    Signed,
    Unsigned,
    SignedChar,
    UnsignedChar,
    Float,
    Bool,
    /// Complex, decimal float, vector or an encoding the producer did not
    /// recognise: the size is still known.
    Other,
}

/// A type expression. Named aggregates, enums and typedefs are referred to
/// by kind and name; their definitions are [`TypeDef`]s.
#[derive(Debug, Clone, PartialEq)]
pub enum Ty {
    Void,
    /// A base type with its spelling (`int`, `unsigned long`, `uint32_t`
    /// when the producer names it so) and size in bytes.
    Base {
        name: String,
        size: u32,
        encoding: Encoding,
    },
    /// A reference to a struct, union, enum or typedef by name.
    Named {
        kind: DefKind,
        name: String,
    },
    /// A pointer (or C++ reference: `reference` true) of `size` bytes.
    Pointer {
        to: Box<Ty>,
        size: u32,
        reference: bool,
    },
    /// An array; `count` is None for an unknown bound (`int a[]`).
    Array {
        of: Box<Ty>,
        count: Option<u64>,
    },
    /// A function type (a pointer to one is `Pointer { to: Function }`).
    Function(Box<Signature>),
    /// `const` and `volatile`.
    Qualified {
        ty: Box<Ty>,
        is_const: bool,
        is_volatile: bool,
    },
    /// A type the producer could not express (a DWARF tag or CodeView leaf
    /// it does not read, a cut at a bound). `size` when the input said it.
    Unknown {
        reason: String,
        size: Option<u64>,
    },
}

/// A function prototype.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Signature {
    pub ret: Option<Ty>,
    /// Parameter names may be empty.
    pub params: Vec<(String, Ty)>,
    pub variadic: bool,
    /// `cdecl`, `stdcall`, `fastcall`, `thiscall`, `vectorcall`, `sysv`,
    /// `win64`, `aapcs`... as the producer states it; None when unstated.
    pub calling_convention: Option<String>,
}

impl Signature {
    /// The return type, `void` when absent.
    pub fn ret(&self) -> Ty {
        self.ret.clone().unwrap_or(Ty::Void)
    }
}

/// One field of a struct or union.
#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    /// Empty for an anonymous member (its type is usually an anonymous
    /// struct or union whose fields are reached through it).
    pub name: String,
    pub ty: Ty,
    /// Byte offset of the field (of the storage unit for a bitfield).
    pub offset: u64,
    /// For a bitfield: the bit offset inside the unit at `offset`, counted
    /// from the unit's least significant bit, and the width in bits.
    pub bits: Option<(u32, u32)>,
}

/// A named struct, union, enum or typedef.
#[derive(Debug, Clone, PartialEq)]
pub struct TypeDef {
    pub kind: DefKind,
    /// The tag or typedef name. Anonymous definitions get a producer-made
    /// name `__anon_<kind>_<id>` and `anonymous` true.
    pub name: String,
    pub anonymous: bool,
    /// Size and alignment in bytes when known (`None` for an incomplete
    /// declaration and for a typedef, whose size is its target's).
    pub size: Option<u64>,
    pub align: Option<u32>,
    /// Struct and union fields in declaration order.
    pub fields: Vec<Field>,
    /// Enum constants in declaration order.
    pub enumerators: Vec<(String, i64)>,
    /// The underlying type of a typedef, or of an enum when stated.
    pub target: Option<Ty>,
    /// Only declared (`struct S;`): no layout.
    pub declaration_only: bool,
    /// `#pragma pack(n)` or `__attribute__((packed))` (1) in force, when the
    /// producer knows it.
    pub pack: Option<u32>,
    /// The linkage (mangled) name of a member function the debug
    /// information declares in the type: it spells the type as the
    /// compiler mangles it, template argument types included, where the
    /// type's own name (`U<1>` for `U<1l>`) does not.
    pub member_linkage: Option<String>,
    /// The addresses of the definitions of its member functions, at most
    /// [`MAX_MEMBER_ADDRESSES`]: where two classes of one name (with
    /// internal linkage, say) are in an image, they tell which one the type
    /// describes.
    pub member_addresses: Vec<u64>,
    /// The debug information declares a member function in the type
    /// (with or without a linkage name or an address).
    pub member_functions: bool,
    /// The names of static members, member functions, nested types and
    /// enumerators the type declares, those a data member of any type has:
    /// one hides that of a base. None where the debug information may leave
    /// some out: g++ writes no static member and no enumeration that the
    /// code does not use.
    pub other_names: Option<Vec<String>>,
    /// The virtual functions whose place in the table at the start of the
    /// type the debug information states: those the type declares, not
    /// those of its bases. Empty where two readings of the type differ.
    pub virtuals: Vec<Virtual>,
    /// The type has a table of virtual functions at its start that no base
    /// brings.
    pub virtual_table: bool,
    /// How the producer says the type is passed (DWARF
    /// `DW_AT_calling_convention` on the type): `Some(true)` by reference
    /// (not trivial for the purpose of calls), `Some(false)` by value.
    pub pass_by_reference: Option<bool>,
    /// Under Microsoft x64 a function that has no `this` returns the type, a
    /// class of 1, 2, 4 or 8 bytes, at an address the caller passes. False
    /// where the debug information does not say so.
    pub returned_in_memory: bool,
    /// Under Microsoft x64 the caller passes the address of a copy of the
    /// type, a class of 1, 2, 4 or 8 bytes, where a parameter has it by
    /// value. False where the debug information does not say so.
    pub passed_in_memory: bool,
    /// The reader kept only the first [`MAX_MEMBERS`] members or
    /// enumerators: the rest are missing, not absent.
    pub members_cut: bool,
    /// The name has several different definitions, each stored under a name
    /// of its own, and this is what they agree on: how many, and the names
    /// of the first [`MAX_DEFINITIONS_NAMED`].
    pub agreed: Option<(usize, Vec<String>)>,
}

/// The most definitions [`TypeDef::agreed`] names.
pub const MAX_DEFINITIONS_NAMED: usize = 8;

/// "2 different definitions, S#1 and S#2": what a `agreed` says.
pub fn definitions_named((count, names): &(usize, Vec<String>)) -> String {
    let more = count.saturating_sub(names.len());
    let listed = match names.as_slice() {
        [first, second] if more == 0 => format!("{first} and {second}"),
        _ if more == 0 => names.join(", "),
        _ => format!("{} and {more} more", names.join(", ")),
    };
    format!("{count} different definitions, {listed}")
}

/// A virtual function a type declares.
#[derive(Debug, Clone, PartialEq)]
pub struct Virtual {
    /// The bytes from where the object's table pointer points to the entry
    /// a call loads.
    pub offset: u64,
    /// The function's own name, without its class.
    pub name: String,
    /// Its prototype, `this` first. The parameters' names are not kept in
    /// the store.
    pub signature: Signature,
}

/// Virtual functions kept per type.
pub const MAX_VIRTUALS: usize = 4096;

/// Addresses of member function definitions kept per type.
pub const MAX_MEMBER_ADDRESSES: usize = 64;

impl TypeDef {
    /// Whether `fields` or `enumerators` lists every member.
    pub fn all_members(&self) -> bool {
        !self.members_cut && self.agreed.is_none()
    }

    pub fn new(kind: DefKind, name: impl Into<String>) -> Self {
        TypeDef {
            kind,
            name: name.into(),
            anonymous: false,
            size: None,
            align: None,
            fields: Vec::new(),
            enumerators: Vec::new(),
            target: None,
            declaration_only: false,
            pack: None,
            member_linkage: None,
            member_addresses: Vec::new(),
            member_functions: false,
            other_names: None,
            virtuals: Vec::new(),
            virtual_table: false,
            pass_by_reference: None,
            returned_in_memory: false,
            passed_in_memory: false,
            members_cut: false,
            agreed: None,
        }
    }
}

/// Where a variable lives, when it is simple enough to say.
#[derive(Debug, Clone, PartialEq)]
pub enum Location {
    /// In a register for the whole function. `name` is the conventional
    /// register name (`rdi`, `x0`, `ecx`).
    Register { name: String },
    /// At a fixed offset from a register (`rbp`, `rsp`, `x29`, `sp`) or
    /// from the canonical frame address (`cfa`).
    Frame { base: String, offset: i64 },
    /// At a fixed address (a static local).
    Static { address: u64 },
    /// The input gives a location that is not one of the above (a location
    /// list, a composite or computed expression); `what` says which.
    Complex { what: String },
    /// No location (optimised out, or a declaration).
    None,
}

/// A parameter or local variable of a function.
#[derive(Debug, Clone, PartialEq)]
pub struct Variable {
    pub name: String,
    pub ty: Ty,
    pub location: Location,
}

/// A function with code.
#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub name: String,
    /// The mangled name when the input has one that differs.
    pub linkage_name: Option<String>,
    /// Entry address as a virtual address of the image.
    pub low: u64,
    /// One past the last byte, when known.
    pub high: Option<u64>,
    pub signature: Signature,
    /// Parameters with their locations, in order (the same names and types
    /// as `signature.params`).
    pub params: Vec<Variable>,
    /// Locals of the function body and nested scopes, flattened.
    pub locals: Vec<Variable>,
    /// The function is external (visible outside its unit).
    pub external: bool,
    /// The entry describes a copy the compiler made of a source function
    /// (a DWARF entry that is an abstract origin's concrete instance or is
    /// artificial): the copy may take its values otherwise than the
    /// prototype says.
    pub clone: bool,
    /// The debug information describes no types where it describes the
    /// function (GCC's `-g1`): the signature's absent result and parameters
    /// are not known to be none.
    pub untyped: bool,
    /// The parameter records could not be paired with the prototype's
    /// positions (a PDB of link-time code generation, whose records need
    /// not come in order): the prototype's names and types are not known
    /// to be its registers'.
    pub params_unpaired: bool,
    /// The parameter records a debug file lists where their count is not
    /// the prototype's (a PDB of link-time code generation): the records
    /// paired by proof, or none (`params_unpaired`), name fewer or more
    /// than its parameters.
    pub param_records: Option<usize>,
    /// How many public symbols a PDB has for code at `low`: more than its
    /// functions there where identical code folding merged one without type
    /// information. None in any other debug file.
    pub publics: Option<usize>,
    /// The names of the symbols at its address, where a PDB has more of them
    /// than functions it describes there.
    pub other_names: Vec<String>,
    /// Its module is one an assembler made, whose record says `void f(void)`
    /// of every routine: no prototype.
    pub assembly: bool,
    /// What else is known to use bytes of its frame.
    pub held: Held,
}

/// Whose bytes of the frame may at another time hold what no debug entry
/// describes: an unnamed temporary of C++.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Sharing {
    /// No local's, or none that is known of (a PDB's are checked against the
    /// code).
    #[default]
    Never,
    /// As `Objects`, but no `volatile` local's if the function's code is not
    /// optimized, which its debug entries do not say for sure.
    Unoptimized,
    /// Those of a local that is an object or `volatile`, or whose address is
    /// taken.
    Objects,
    /// Those of a local of a block inside the function's body.
    Blocks,
}

/// Variables of a function that hold bytes of its frame and are not among
/// its parameters and locals at one place: those of the functions inlined
/// into it, and those a location list places there for a time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Held {
    pub vars: Vec<HeldVar>,
    /// The function's locals, by index, of a DWARF block inside its body.
    pub inner: Vec<usize>,
    pub sharing: Sharing,
    /// Another variable may be anywhere in the frame: its place could not
    /// be read, or a bound left it out.
    pub lost: bool,
}

/// One place of a variable that holds bytes of a frame.
#[derive(Debug, Clone, PartialEq)]
pub struct HeldVar {
    pub var: Variable,
    /// The bytes it has there, where not all of it (a part of a variable
    /// that is split).
    pub bytes: Option<u64>,
}

/// A global variable at a fixed address.
#[derive(Debug, Clone, PartialEq)]
pub struct Global {
    pub name: String,
    pub linkage_name: Option<String>,
    pub address: u64,
    pub ty: Ty,
    /// The names the public symbols give at the address (a PDB only): the
    /// linker leaves one place to identical read-only data, and each of
    /// its names. 0 where there are none.
    pub publics: usize,
    /// How many bytes from the address on are the global's whatever its
    /// type says: to the next symbol, and of a vtable the slots that hold a
    /// function. None where nothing says so.
    pub room: Option<u64>,
}

/// A function the debug information has no record of beside its public
/// symbol: a name and an address, and no prototype.
#[derive(Debug, Clone, PartialEq)]
pub struct PublicFunction {
    /// The qualified name `linkage_name` decodes to, or it as it is.
    pub name: String,
    /// The first of the symbols at the address, by the name's bytes.
    pub linkage_name: String,
    pub address: u64,
    /// The symbols there: more than one where the linker merged functions.
    pub names: usize,
    /// The names of those, where there are several.
    pub other_names: Vec<String>,
    /// The prototype its one name states ([`super::decorated`]).
    pub signature: Option<Signature>,
}

/// Facts that tie a debug file to an image.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DebugIdentity {
    /// ELF `.note.gnu.build-id` descriptor.
    pub build_id: Option<Vec<u8>>,
    /// PDB info stream GUID, in the byte order of the file.
    pub pdb_guid: Option<[u8; 16]>,
    /// PDB age (from the DBI stream when present, else the info stream).
    pub pdb_age: Option<u32>,
}

/// A string literal of one character or none, as its symbol says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShortLiteral {
    pub address: u64,
    /// Its bytes, the NUL with them.
    pub size: u8,
    pub before: Before,
}

/// What ends where a [`ShortLiteral`] starts: a pointer there may be its end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Before {
    /// The linker placed nothing that ends there.
    Nothing,
    /// Another string literal alone, which starts at this address.
    Literal(u64),
    /// Something else, or it is not known.
    Unknown,
}

/// What one debug-info reader found.
#[derive(Debug, Clone, Default)]
pub struct DebugInfo {
    /// `dwarf` or `pdb`.
    pub format: &'static str,
    /// For DWARF the highest unit version seen (2..=5); for PDB the info
    /// stream version.
    pub version: u32,
    pub identity: DebugIdentity,
    /// Named and anonymous struct, union, enum and typedef definitions,
    /// deduplicated by (kind, name) when identical; a second, different
    /// definition of one name is kept with a suffixed name
    /// (`name#2`) and a problem is reported.
    pub types: Vec<TypeDef>,
    pub functions: Vec<Function>,
    pub globals: Vec<Global>,
    /// The functions only the public symbols name.
    pub public_functions: Vec<PublicFunction>,
    /// Where the file has any symbol at all, also ones that name nothing of
    /// the source (a string literal's).
    pub symbols: Vec<u64>,
    /// The string literals of `char` whose symbol says that they have one
    /// character or none, and their bytes with the NUL (a PDB's).
    pub short_literals: Vec<ShortLiteral>,
    /// Compilation units (DWARF) or modules (PDB) read, and how many could
    /// not be read.
    pub units: usize,
    pub units_failed: usize,
    /// Distinct names longer than [`MAX_DEBUG_NAME_BYTES`] that were cut
    /// ([`debug_name`]), however often each was read.
    pub names_cut: usize,
    /// Why the result is partial, at most [`MAX_PROBLEMS`]; `problem_count`
    /// counts all.
    pub problems: Vec<String>,
    pub problem_count: usize,
    /// A bound was reached: the result is cut.
    pub truncated: bool,
    /// The locals a PDB places in its functions' frames, by entry; `None`
    /// where more than one function starts.
    pub frames: BTreeMap<u64, Option<Frame>>,
    /// The same from the stack pointer at entry (`super::frame_slots`).
    pub frame_slots: BTreeMap<u64, Vec<FrameSlot>>,
    /// The variables a PDB places in registers, by the function's entry;
    /// `None` where more than one function starts.
    pub register_locals: BTreeMap<u64, Option<Vec<RegisterLocal>>>,
}

/// A variable or parameter of a function, or of one inlined there, and the code in which registers hold it.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisterLocal {
    pub name: String,
    pub parameter: bool,
    /// It is one of a function inlined there: only what it holds counts.
    pub inlined: bool,
    /// It has a place in memory too, or its address is taken: a register
    /// then only holds what it was at one time. Of an inlined one: where it
    /// is could not be read ([`Self::unread`]).
    pub memory: bool,
    pub kind: RegisterKind,
    /// The bytes of its type, and whether that is a signed integer.
    pub size: u32,
    pub signed: bool,
    /// The bytes of what a pointer points to; 0 where they are not known.
    pub to: u64,
    /// The type of a pointer or an `enum`, which `kind` and `size` do not say.
    pub ty: Option<Ty>,
    /// The code of the block it is declared in; `None` for the function.
    pub block: Option<(u64, u64)>,
    pub ranges: Vec<RegisterRange>,
}

impl RegisterLocal {
    /// Whether it is one of an inlined function at places that are not known:
    /// any value of the function may be it.
    pub fn unread(&self) -> bool {
        self.inlined && self.memory
    }
}

/// What a type says of a register that holds a value of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterKind {
    /// A pointer or a reference.
    Pointer,
    /// An integer, a character, a `bool` or an `enum`.
    Integer,
    Float,
    /// Anything else, a small structure too.
    Other,
}

/// The code (first byte, one past the last) at whose instructions a register
/// holds a variable.
#[derive(Debug, Clone, PartialEq)]
pub struct RegisterRange {
    pub register: &'static str,
    /// The register holds a part of the variable, or the record says that it
    /// may hold something else: no value there is known to be the variable's.
    pub doubtful: bool,
    pub live: Vec<(u64, u64)>,
}

/// The frame locals of one function.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Frame {
    /// One past the function's last byte.
    pub end: u64,
    /// Every variable with a place in the frame, those of the functions
    /// inlined here too.
    pub locals: Vec<FrameLocal>,
    /// Another variable may be anywhere in the frame ([`Held::lost`]).
    pub lost: bool,
}

/// A variable at an offset from a register of the function's body.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameLocal {
    pub name: String,
    pub ty: Ty,
    pub base: &'static str,
    pub offset: i64,
    /// The code (first byte, one past the last) in which the bytes hold it;
    /// `None` where that is not known: it may be the whole function.
    pub live: Option<Vec<(u64, u64)>>,
    /// The function's own local at this one place. Any other only holds
    /// the bytes against such a one.
    pub shown: bool,
}

/// A local variable at an offset from the stack pointer at entry.
#[derive(Debug, Clone, PartialEq)]
pub struct FrameSlot {
    pub name: String,
    pub ty: Ty,
    pub offset: i64,
}

impl DebugInfo {
    pub fn problem(&mut self, text: impl Into<String>) {
        self.problem_count += 1;
        if self.problems.len() < MAX_PROBLEMS {
            self.problems.push(text.into());
        }
    }

    /// The line saying how many names were cut ([`DebugInfo::names_cut`]),
    /// first: later problems may pass the bound.
    pub fn names_cut_problem(&mut self) {
        if self.names_cut == 0 {
            return;
        }
        let n = self.names_cut;
        let names = if n == 1 { "name" } else { "names" };
        self.problem_count += 1;
        self.problems.insert(
            0,
            format!(
                "{n} {names} longer than {MAX_DEBUG_NAME_BYTES} bytes were cut; each ends in … \
                 and a hash of the whole name"
            ),
        );
        self.problems.truncate(MAX_PROBLEMS);
    }

    /// Anything not read completely.
    pub fn is_partial(&self) -> bool {
        self.truncated || self.problem_count > 0 || self.units_failed > 0
    }
}

/// Bounds for a debug-info reader, chosen by the caller.
#[derive(Debug, Clone, Copy)]
pub struct DebugLimits {
    /// Total items (types + functions + globals) kept.
    pub max_items: usize,
    /// Variables kept per function (parameters + locals).
    pub max_variables_per_function: usize,
    /// DIEs or CodeView records visited in all.
    pub max_records: usize,
    /// Bytes of one input stream or section the reader will look at.
    pub max_section_bytes: usize,
}

impl Default for DebugLimits {
    fn default() -> Self {
        DebugLimits {
            max_items: 400_000,
            max_variables_per_function: 512,
            max_records: 50_000_000,
            max_section_bytes: 1 << 30,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_name_ends_in_the_hash_of_all_of_it() {
        // Within the limit: whole, not cut.
        let short = "a".repeat(MAX_DEBUG_NAME_BYTES);
        assert_eq!(debug_name(short.as_bytes()), (short.clone(), None));
        let mut joined = short.clone();
        assert!(cut_debug_name(&mut joined).is_none());
        assert_eq!(joined, short);
        // Two names that differ only past what is decoded stay apart, and
        // one name is cut the same way twice.
        let one = format!("{}x", "b".repeat(200_000));
        let two = format!("{}y", "b".repeat(200_000));
        let (a, cut) = debug_name(one.as_bytes());
        assert!(cut.is_some() && a.len() <= MAX_DEBUG_NAME_BYTES && a.contains('…'));
        assert_ne!(a, debug_name(two.as_bytes()).0);
        assert_eq!(a, debug_name(one.as_bytes()).0);
        // A joined name is hashed over all of it too.
        let (mut p, mut q) = (one.clone(), two.clone());
        assert_eq!(cut_debug_name(&mut p), cut);
        assert!(cut_debug_name(&mut q).is_some_and(|other| Some(other) != cut));
        assert_ne!(p, q);
        assert_eq!(p, a);
        // Cut on a character boundary.
        let wide = "é".repeat(MAX_DEBUG_NAME_BYTES);
        let (w, _) = debug_name(wide.as_bytes());
        assert!(w.len() <= MAX_DEBUG_NAME_BYTES && w.starts_with("éé"));
        // Read a piece at a time: the same name.
        let mut pieces = DebugName::default();
        for chunk in one.as_bytes().chunks(777) {
            pieces.push(chunk);
        }
        assert_eq!(pieces.finish(), (a, cut));
    }
}
