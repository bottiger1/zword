//! Load debug info for a binary from a file the caller names: DWARF from
//! the ELF itself or from a separate debug file, PDB for a PE. Nothing is
//! fetched. The file's identity (build ID, PDB GUID and age) must match the
//! binary's, unless the caller forces it. The import is one annotation
//! revision of source `debug_info`.

use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::Instant,
};

use anyhow::{Context, Result};
use object::{Object, ObjectSection};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{
    c::{self, Resolver},
    dwarf, layout,
    model::{
        Abi, DebugIdentity, DebugInfo, DebugLimits, DefKind, Encoding, Global, Location, Sharing,
        Signature, Ty, TypeDef, Variable,
    },
    pdb,
    store::{self},
    tools::{self, Target},
};
use crate::{
    annotations::{self, Applied, Edit, address_key, load, one_of, tools::Writer},
    onecall::Session,
};

/// Bytes of a debug file read.
pub const MAX_DEBUG_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;
/// Bytes of one decompressed DWARF section.
const MAX_SECTION_BYTES: u64 = 1024 * 1024 * 1024;
/// Decompressed bytes of all DWARF sections of one file together (TP-M1,
/// P1-L3). The decompressor reserves (and for zstd zero-fills) the claimed
/// size before decoding, so nine sections at the per-section limit kept
/// about 9 GiB resident.
const MAX_DWARF_TOTAL_BYTES: u64 = 1024 * 1024 * 1024;
/// Claimed expansion of one compressed section over its stored bytes.
/// Compiler DWARF compresses about 3-10:1; runs of zeros reach 1,000:1
/// (zlib) or 4,000:1 (zstd), which is what an amplification needs.
const MAX_COMPRESSION_RATIO: u64 = 64;
/// Sections this small are read whatever their ratio.
const SMALL_SECTION_BYTES: u64 = 1024 * 1024;

/// Whether to decompress a section of `stored` bytes that claims
/// `claimed` bytes uncompressed, charging `total`. A refusal is recorded in
/// `problems`, and the section is then not read (the import is partial).
fn admit_section(
    name: &str,
    compressed: bool,
    stored: u64,
    claimed: u64,
    total: &mut u64,
    problems: &mut Vec<String>,
) -> bool {
    if claimed > MAX_SECTION_BYTES {
        problems.push(format!(
            "{name} claims {claimed} bytes uncompressed; at most {MAX_SECTION_BYTES} are read"
        ));
        return false;
    }
    if compressed
        && claimed > SMALL_SECTION_BYTES
        && claimed > stored.saturating_mul(MAX_COMPRESSION_RATIO)
    {
        problems.push(format!(
            "{name} claims {claimed} bytes from {stored} compressed, more than \
             {MAX_COMPRESSION_RATIO}:1; not read"
        ));
        return false;
    }
    // Stored sections are bounded by the file's own size limit; only
    // decompressed bytes are charged.
    if compressed {
        if total.saturating_add(claimed) > MAX_DWARF_TOTAL_BYTES {
            problems.push(format!(
                "{name} not read: the compressed DWARF sections expand to more than \
                 {MAX_DWARF_TOTAL_BYTES} bytes together"
            ));
            return false;
        }
        *total += claimed;
    }
    true
}
/// Bytes of edits one import writes; the rest of a revision is framing.
const MAX_IMPORT_BYTES: usize = 256 * 1024 * 1024;
const _: () = assert!((MAX_IMPORT_BYTES + (4 << 20)) as u64 <= annotations::MAX_REVISION_BYTES);
// The types of one file, and as much of a person's or another import.
const _: () = assert!(2 * MAX_IMPORT_BYTES <= annotations::MAX_SET_BYTES);

#[cfg(test)]
thread_local! {
    /// Tests: an import size bound of their own, for this thread.
    static TEST_IMPORT_BOUND: std::cell::Cell<Option<usize>> = const { std::cell::Cell::new(None) };
}

/// The bytes one import stores at most: [`MAX_IMPORT_BYTES`].
fn import_bound() -> usize {
    #[cfg(test)]
    if let Some(bound) = TEST_IMPORT_BOUND.with(std::cell::Cell::get) {
        return bound;
    }
    MAX_IMPORT_BYTES
}
/// Value bytes of one entry before it is slimmed.
const SLIM_VALUE_BYTES: usize = annotations::MAX_VALUE_BYTES - 1024;
/// Serialized bytes of one part of a long enum's enumerators: half an
/// entry, which leaves room for the entry's other members and for the
/// quoting packing adds.
const ENUM_PART_BYTES: usize = SLIM_VALUE_BYTES / 2;
/// Problems shown in a reply.
const MAX_SHOWN_PROBLEMS: usize = 32;

/// What a `load_debug_info` call asks.
#[derive(Debug, Clone, Default)]
pub struct Load {
    /// The debug file; None reads DWARF from the binary itself.
    pub path: Option<PathBuf>,
    /// Import even when the identity does not match or cannot be checked.
    pub force: bool,
    /// Replace entries a user or an agent declared (otherwise they are
    /// kept and listed as skipped).
    pub replace: bool,
    /// Read and report; store nothing.
    pub dry_run: bool,
    /// Import the type definitions only: no signature, variable or global,
    /// which name addresses of the build the file describes. Allowed from
    /// a file of another build (its entries are then marked forced).
    pub types_only: bool,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// A GUID as Windows prints it, from its stored bytes.
fn guid_text(guid: &[u8; 16]) -> String {
    format!(
        "{:08X}-{:04X}-{:04X}-{}-{}",
        u32::from_le_bytes([guid[0], guid[1], guid[2], guid[3]]),
        u16::from_le_bytes([guid[4], guid[5]]),
        u16::from_le_bytes([guid[6], guid[7]]),
        hex(&guid[8..10]).to_uppercase(),
        hex(&guid[10..16]).to_uppercase()
    )
}

fn identity_json(identity: &DebugIdentity) -> Value {
    let mut value = json!({});
    if let Some(build_id) = &identity.build_id {
        value["build_id"] = json!(hex(build_id));
    }
    if let Some(guid) = &identity.pdb_guid {
        value["pdb_guid"] = json!(guid_text(guid));
    }
    if let Some(age) = identity.pdb_age {
        value["pdb_age"] = json!(age);
    }
    value
}

fn read_file(path: &Path) -> Result<Vec<u8>> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    file.seek(SeekFrom::Start(0))?;
    let length = file.metadata()?.len();
    anyhow::ensure!(
        length <= MAX_DEBUG_FILE_BYTES,
        "{} is {length} bytes; debug files of at most {MAX_DEBUG_FILE_BYTES} bytes are read",
        path.display()
    );
    let mut bytes = Vec::new();
    file.take(MAX_DEBUG_FILE_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// A file read in the ranges a parser asks for (each range read once and
/// kept), within [`MAX_DEBUG_FILE_BYTES`].
type CachedFile = object::read::ReadCache<fs::File>;

fn open_cached(path: &Path) -> Result<CachedFile> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    file.seek(SeekFrom::Start(0))?;
    let length = file.metadata()?.len();
    anyhow::ensure!(
        length <= MAX_DEBUG_FILE_BYTES,
        "{} is {length} bytes; debug files of at most {MAX_DEBUG_FILE_BYTES} bytes are read",
        path.display()
    );
    Ok(object::read::ReadCache::new(file))
}

/// The SHA-256 of a file (hexadecimal), its size and its first 16 bytes,
/// read in pieces.
fn digest_file(path: &Path) -> Result<(String, usize, Vec<u8>)> {
    let mut file = fs::File::open(path).with_context(|| format!("opening {}", path.display()))?;
    file.seek(SeekFrom::Start(0))?;
    let length = file.metadata()?.len();
    anyhow::ensure!(
        length <= MAX_DEBUG_FILE_BYTES,
        "{} is {length} bytes; debug files of at most {MAX_DEBUG_FILE_BYTES} bytes are read",
        path.display()
    );
    let mut reader = file.take(MAX_DEBUG_FILE_BYTES + 1);
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1 << 16];
    let mut head = Vec::new();
    let mut size = 0usize;
    loop {
        let read = reader.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        if head.len() < 16 {
            let take = (16 - head.len()).min(read);
            head.extend_from_slice(&buffer[..take]);
        }
        hasher.update(&buffer[..read]);
        size += read;
    }
    Ok((hex(&hasher.finalize()), size, head))
}

/// The binary's identity: its build ID or CodeView record.
fn binary_identity(data: &CachedFile) -> (DebugIdentity, Option<String>) {
    let mut identity = DebugIdentity::default();
    let mut pdb_path = None;
    if let Ok(file) = object::File::parse(data) {
        if let Ok(Some(build_id)) = file.build_id() {
            identity.build_id = Some(build_id.to_vec());
        }
        if let Ok(Some(info)) = file.pdb_info() {
            identity.pdb_guid = Some(info.guid());
            identity.pdb_age = Some(info.age());
            pdb_path = Some(String::from_utf8_lossy(info.path()).into_owned());
        }
    }
    (identity, pdb_path)
}

/// DWARF sections of an ELF, decompressed within bounds.
struct ElfDwarf<'a> {
    sections: HashMap<&'static str, std::borrow::Cow<'a, [u8]>>,
    little_endian: bool,
    arch: dwarf::Arch,
    build_id: Option<Vec<u8>>,
    /// The symbols the image defines at address 0
    /// ([`dwarf::Sections::at_zero`]).
    at_zero: Vec<dwarf::ZeroSymbol>,
    problems: Vec<String>,
}

/// The last to be read where the sections together are too large: those that
/// only say more of what others give.
const DWARF_SECTIONS: [&str; 11] = [
    ".debug_info",
    ".debug_abbrev",
    ".debug_str",
    ".debug_line_str",
    ".debug_str_offsets",
    ".debug_addr",
    ".debug_ranges",
    ".debug_rnglists",
    ".debug_types",
    ".debug_loc",
    ".debug_loclists",
];

fn elf_dwarf(data: &CachedFile) -> Result<ElfDwarf<'_>> {
    let file = object::File::parse(data).context("the debug file is not an object file")?;
    let arch = match file.architecture() {
        object::Architecture::X86_64 => dwarf::Arch::X86_64,
        object::Architecture::I386 => dwarf::Arch::X86,
        object::Architecture::Aarch64 => dwarf::Arch::Aarch64,
        object::Architecture::Arm => dwarf::Arch::Arm,
        _ => dwarf::Arch::Other,
    };
    let mut out = ElfDwarf {
        sections: HashMap::new(),
        little_endian: file.is_little_endian(),
        arch,
        build_id: file.build_id().ok().flatten().map(<[u8]>::to_vec),
        at_zero: at_zero(&file),
        problems: Vec::new(),
    };
    let mut total = 0;
    for name in DWARF_SECTIONS {
        let Some(section) = file.section_by_name(name) else {
            continue;
        };
        match section.compressed_data() {
            Ok(compressed) => {
                if !admit_section(
                    name,
                    compressed.format != object::CompressionFormat::None,
                    compressed.data.len() as u64,
                    compressed.uncompressed_size,
                    &mut total,
                    &mut out.problems,
                ) {
                    continue;
                }
                // The decompressor reserves the declared size up front. A
                // size the stored bytes cannot expand to is refused before
                // that: a 700-byte file must not ask for a gigabyte.
                if compressed.format != object::CompressionFormat::None
                    && compressed.uncompressed_size > max_expansion(compressed.data.len())
                {
                    out.problems.push(format!(
                        "{name} claims {} bytes uncompressed, more than its {} stored bytes can \
                         hold",
                        compressed.uncompressed_size,
                        compressed.data.len()
                    ));
                    continue;
                }
                match compressed.decompress() {
                    Ok(data) => {
                        out.sections.insert(name, data);
                    }
                    Err(error) => out.problems.push(format!("{name}: {error}")),
                }
            }
            Err(error) => out.problems.push(format!("{name}: {error}")),
        }
    }
    Ok(out)
}

/// The functions (`STT_FUNC`, `STT_GNU_IFUNC`) and variables
/// (`STT_OBJECT`) the image's symbol tables define at address 0, in an
/// allocated section (code or data, also one a separate debug file keeps as
/// `SHT_NOBITS`), with their binding and, for a local one, the `STT_FILE`
/// symbol last before it where no other `STT_FILE` of its table has its
/// name (GCC writes basenames: d1/u.c and d2/u.c are both u.c). None in a
/// relocatable object: every section of one is at 0 and its entries'
/// addresses are unrelocated.
fn at_zero<'d, R: object::ReadRef<'d>>(file: &object::File<'d, R>) -> Vec<dwarf::ZeroSymbol> {
    use object::ObjectSymbol;
    // The basename of an STT_FILE symbol.
    fn file_name<'d, R: object::ReadRef<'d>>(symbol: &object::Symbol<'d, '_, R>) -> Option<String> {
        match symbol.flags() {
            object::SymbolFlags::Elf { st_info, .. }
                if st_info.st_type() == object::elf::STT_FILE =>
            {
                Some(dwarf::basename(symbol.name().unwrap_or_default()).to_owned())
            }
            _ => None,
        }
    }
    if file.kind() == object::ObjectKind::Relocatable {
        return Vec::new();
    }
    let mut out = Vec::new();
    for table in [file.symbols(), file.dynamic_symbols()] {
        let table: Vec<_> = table.collect();
        let mut files: HashMap<String, usize> = HashMap::new();
        for name in table.iter().filter_map(file_name) {
            *files.entry(name).or_default() += 1;
        }
        // The source file of the local symbols that follow, in table order,
        // where its name is the only one of its table.
        let mut source: Option<String> = None;
        for symbol in table {
            let object::SymbolFlags::Elf { st_info, .. } = symbol.flags() else {
                continue;
            };
            let kind = st_info.st_type();
            if let Some(name) = file_name(&symbol) {
                source = (files.get(&name) == Some(&1)).then_some(name);
                continue;
            }
            let function = if kind == object::elf::STT_FUNC || kind == object::elf::STT_GNU_IFUNC {
                true
            } else if kind == object::elf::STT_OBJECT {
                false
            } else {
                continue;
            };
            let bind = st_info.st_bind();
            let global = if bind == object::elf::STB_GLOBAL || bind == object::elf::STB_WEAK {
                true
            } else if bind == object::elf::STB_LOCAL {
                false
            } else {
                continue;
            };
            let object::SymbolSection::Section(index) = symbol.section() else {
                continue;
            };
            let allocated = file.section_by_index(index).is_ok_and(|section| {
                matches!(section.flags(), object::SectionFlags::Elf { sh_flags, .. }
                    if sh_flags.contains(object::elf::SHF_ALLOC))
            });
            if symbol.address() != 0 || !allocated {
                continue;
            }
            let Ok(name) = symbol.name() else { continue };
            if out.len() >= dwarf::MAX_ZERO_SYMBOLS {
                return out;
            }
            let symbol = dwarf::ZeroSymbol {
                name: name.to_owned(),
                function,
                global,
                file: if global { None } else { source.clone() },
            };
            // A global symbol is listed in both tables: it is one symbol.
            if !out.contains(&symbol) {
                out.push(symbol);
            }
        }
    }
    out
}

/// The most bytes `stored` compressed bytes can expand to. Deflate reaches
/// at most 1032:1. Zstandard's densest block is a 3-byte RLE block of
/// 128 KiB, about 43,700:1; 65,536:1 bounds both, with a constant for the
/// frame overhead of tiny sections.
fn max_expansion(stored: usize) -> u64 {
    (stored as u64)
        .saturating_mul(65_536)
        .saturating_add(65_536)
}

/// The import of one debug file, ready to write.
struct Import {
    edits: Vec<Edit>,
    bytes: usize,
    counts: HashMap<&'static str, usize>,
    skipped_declared: usize,
    /// Entries of a matched debug file a forced import left in place (T2).
    skipped_matched: usize,
    slimmed: usize,
    dropped: Vec<String>,
    dropped_count: usize,
    truncated: bool,
    /// The bytes the import stores at most ([`MAX_IMPORT_BYTES`]).
    bound: usize,
    /// Past the bound: the keys of the entries refused, of each kind. A key
    /// another entry wrote (functions folded to one address, a type listed
    /// twice) is not counted as not stored: [`Import::not_stored`].
    refused: Vec<(&'static str, String)>,
}

impl Import {
    /// Notes an entry of `kind` at `key` the bound left out.
    fn refuse(&mut self, kind: &'static str, key: &str) {
        self.refused.push((kind, key.to_owned()));
    }

    /// The keys of each kind the bound left out that no entry of the import
    /// wrote, each counted once.
    fn not_stored(&self) -> std::collections::BTreeMap<&'static str, usize> {
        let written: std::collections::HashSet<(&str, &str)> = self
            .edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Set { kind, key, .. } => Some((kind.as_str(), key.as_str())),
                _ => None,
            })
            .collect();
        let absent: std::collections::BTreeSet<(&'static str, &str)> = self
            .refused
            .iter()
            .map(|(kind, key)| (*kind, key.as_str()))
            .filter(|at| !written.contains(at))
            .collect();
        let mut counts = std::collections::BTreeMap::new();
        for (kind, _) in absent {
            *counts.entry(kind).or_default() += 1;
        }
        counts
    }

    /// What the bound left out, per kind (`typedef: 939`), and a line
    /// saying so; None when the import is whole.
    fn truncation(&self) -> Option<(Value, String)> {
        if !self.truncated {
            return None;
        }
        let not_stored = self.not_stored();
        let kinds: serde_json::Map<String, Value> = not_stored
            .iter()
            .map(|(kind, count)| (kind.trim_start_matches("type.").to_owned(), json!(count)))
            .collect();
        let listed: Vec<String> = not_stored
            .iter()
            .map(|(kind, count)| format!("{count} {}", kind.trim_start_matches("type.")))
            .collect();
        let line = if listed.is_empty() {
            format!(
                "The import reached its size bound ({} bytes); each entry past it has its key \
                 stored by another entry (functions folded to one address, a definition listed \
                 twice).",
                self.bound
            )
        } else {
            format!(
                "The import reached its size bound ({} bytes); not stored: {}.",
                self.bound,
                listed.join(", ")
            )
        };
        Some((Value::Object(kinds), line))
    }

    fn push(&mut self, kind: &'static str, key: String, value: Value) -> bool {
        // Measured as stored: packing quotes the inner text again.
        let measure = |value: &Value| serde_json::to_vec(value).map_or(usize::MAX, |b| b.len());
        let mut value = store::pack(value);
        let mut size = measure(&value);
        let mut slimmed = false;
        if size > SLIM_VALUE_BYTES {
            // Drop the readable parts first: the C text and listed locals.
            let mut unpacked = store::unpack(&value).into_owned();
            if let Some(object) = unpacked.as_object_mut() {
                object.remove("decl");
                object.remove("locals");
                object.remove("virtuals");
                object.remove("virtual_types");
                object.remove("registers");
                object.remove("elsewhere");
                object.remove("code_bytes");
            }
            value = store::pack(unpacked);
            size = measure(&value);
            slimmed = true;
        }
        if size > SLIM_VALUE_BYTES {
            self.dropped_count += 1;
            if self.dropped.len() < MAX_SHOWN_PROBLEMS {
                self.dropped.push(format!(
                    "{} {key}: the entry would be {size} bytes, above the {} byte bound",
                    kind.trim_start_matches("type."),
                    annotations::MAX_VALUE_BYTES
                ));
            }
            return true;
        }
        if self.truncated || self.bytes + size + key.len() > self.bound {
            self.truncated = true;
            self.refuse(kind, &key);
            return false;
        }
        self.bytes += size + key.len() + 64;
        self.slimmed += usize::from(slimmed);
        *self.counts.entry(kind).or_default() += 1;
        self.edits.push(Edit::set(kind, key, value));
        true
    }
}

/// Definitions of the debug file, for sizes.
struct DebugResolver<'a> {
    defs: HashMap<(DefKind, &'a str), &'a TypeDef>,
}

impl<'a> DebugResolver<'a> {
    fn of(info: &'a DebugInfo) -> Self {
        DebugResolver {
            defs: info
                .types
                .iter()
                .map(|def| ((def.kind, def.name.as_str()), def))
                .collect(),
        }
    }
}

impl Resolver for DebugResolver<'_> {
    fn lookup(&self, kind: DefKind, name: &str) -> Option<TypeDef> {
        self.defs.get(&(kind, name)).map(|def| (*def).clone())
    }

    fn layout_of(&self, kind: DefKind, name: &str) -> Option<(Option<u64>, Option<u32>, bool)> {
        self.defs
            .get(&(kind, name))
            .map(|def| (def.size, def.align, def.declaration_only))
    }
}

/// How a value of `ty` is passed or returned, for comparing signatures
/// that share an address: a `float` or `double`, an integer, pointer or
/// enum of up to eight bytes, nothing (`void`), or another type of its
/// size (an aggregate, a wider scalar), None where that is not known.
fn passing_class(ty: &Ty, abi: &Abi, resolver: &dyn Resolver, depth: usize) -> Option<String> {
    if depth > 16 {
        return None;
    }
    Some(match ty {
        Ty::Void => "void".to_owned(),
        Ty::Base {
            encoding: Encoding::Float,
            size: size @ (4 | 8),
            ..
        } => format!("float{size}"),
        Ty::Base { encoding, size, .. } if *encoding != Encoding::Float && *size <= 8 => {
            "integer".to_owned()
        }
        Ty::Pointer { .. }
        | Ty::Named {
            kind: DefKind::Enum,
            ..
        } => "integer".to_owned(),
        Ty::Qualified { ty, .. } => return passing_class(ty, abi, resolver, depth + 1),
        Ty::Named {
            kind: DefKind::Typedef,
            name,
        } => {
            let target = resolver.lookup(DefKind::Typedef, name)?.target?;
            return passing_class(&target, abi, resolver, depth + 1);
        }
        other => format!("other{}", layout::size_align(other, abi, resolver)?.0),
    })
}

/// The passing classes of a signature's result and parameters, in order,
/// with whether it takes more ([`passing_class`]); None where one is not
/// known.
fn passing_classes(
    signature: &Signature,
    abi: &Abi,
    resolver: &dyn Resolver,
) -> Option<Vec<String>> {
    let mut classes = vec![passing_class(&signature.ret(), abi, resolver, 0)?];
    for (_, ty) in &signature.params {
        classes.push(passing_class(ty, abi, resolver, 0)?);
    }
    classes.push(signature.variadic.to_string());
    Some(classes)
}

fn location_json(location: &Location) -> Value {
    match location {
        Location::Register { name } => json!({"register": name}),
        Location::Frame { base, offset } => json!({"base": base, "offset": offset}),
        Location::Static { address } => json!({"static": format!("0x{address:x}")}),
        Location::Complex { what } => json!({"complex": what}),
        Location::None => json!(null),
    }
}

/// Whether the x86-64 function at `low` starts as GCC's code does at `-O0`,
/// `push rbp; mov rbp, rsp`. Its optimized code does only for an option, or
/// for a frame of variable size or alignment (`and rsp, -64`).
fn has_frame_pointer<'d>(image: &object::File<'d, impl object::ReadRef<'d>>, low: u64) -> bool {
    use object::{Object, ObjectSection, SectionKind};
    if image.architecture() != object::Architecture::X86_64 {
        return false;
    }
    let mut sections = image
        .sections()
        .filter(|section| section.kind() == SectionKind::Text);
    let Some(code) = sections.find_map(|section| {
        let at = usize::try_from(low.checked_sub(section.address())?).ok()?;
        section.data().ok()?.get(at..)
    }) else {
        return false;
    };
    let code = code.strip_prefix(&[0xf3, 0x0f, 0x1e, 0xfa]).unwrap_or(code);
    code.strip_prefix(&[0x55, 0x48, 0x89, 0xe5])
        .is_some_and(|rest| {
            !rest.starts_with(&[0x48, 0x83, 0xe4]) && !rest.starts_with(&[0x48, 0x81, 0xe4])
        })
}

/// Whether a variable of the type `ty` is one value, which GCC keeps as one
/// where nothing takes its address: no object or array, no complex number
/// (its halves are written apart), and a `volatile` one only
/// where `volatile`.
fn one_value(ty: &Ty, volatile: bool, resolver: &dyn Resolver, depth: usize) -> bool {
    match ty {
        Ty::Base { encoding, .. } => *encoding != Encoding::Other,
        Ty::Pointer { .. } => true,
        Ty::Qualified {
            ty, is_volatile, ..
        } if depth < 32 => {
            (volatile || !is_volatile) && one_value(ty, volatile, resolver, depth + 1)
        }
        Ty::Named {
            kind: DefKind::Enum,
            ..
        } => true,
        Ty::Named {
            kind: DefKind::Typedef,
            name,
        } if depth < 32 => resolver
            .lookup(DefKind::Typedef, name)
            .and_then(|typedef| typedef.target)
            .is_some_and(|target| one_value(&target, volatile, resolver, depth + 1)),
        _ => false,
    }
}

/// A variable in the frame: its first byte and one past the last (the last
/// there is where its size is not known) from the stack pointer at entry.
struct Slot<'a> {
    variable: &'a Variable,
    offset: i64,
    end: i64,
    /// The function's own, there in all of the function.
    shown: bool,
}

impl Slot<'_> {
    /// Whether `other` is another variable in some of the bytes.
    fn shares(&self, other: &Self) -> bool {
        let same = |slot: &Self| (slot.offset, slot.end);
        ((&self.variable.name, &self.variable.ty) != (&other.variable.name, &other.variable.ty)
            || same(self) != same(other))
            && other.offset < self.end
            && self.offset < other.end
    }
}

/// A frame location as an offset from the stack pointer at entry, when
/// the base allows it: the canonical frame address always; the frame
/// pointer under the standard prologue (`push rbp; mov rbp, rsp`).
fn entry_slot(abi: &Abi, location: &Location) -> Option<(i64, &'static str)> {
    let Location::Frame { base, offset } = location else {
        return None;
    };
    match (abi.name, base.as_str()) {
        ("sysv-x86_64" | "win64", "cfa") => Some((offset.checked_add(8)?, "cfa")),
        ("sysv-x86_64", "rbp") => Some((offset.checked_sub(8)?, "rbp")),
        ("sysv-i386" | "win32-x86", "cfa") => Some((offset.checked_add(4)?, "cfa")),
        ("sysv-i386", "ebp") => Some((offset.checked_sub(4)?, "ebp")),
        ("aapcs64" | "apple-arm64" | "aapcs32", "cfa") => Some((*offset, "cfa")),
        _ => None,
    }
}

fn convert(
    info: &DebugInfo,
    abi: &Abi,
    debug_file: &str,
    set: &annotations::AnnotationSet,
    replace: bool,
    forced: bool,
    types_only: bool,
) -> Import {
    convert_bounded(
        info,
        abi,
        debug_file,
        set,
        replace,
        forced,
        types_only,
        import_bound(),
    )
}

/// [`convert`], storing at most `bound` bytes; past it, what is left is
/// counted per kind, not stored. The frame locals of a PDB are the first to
/// go, the virtual functions of the types the second: neither takes room from
/// a type or a prototype.
#[allow(clippy::too_many_arguments)]
fn convert_bounded(
    info: &DebugInfo,
    abi: &Abi,
    debug_file: &str,
    set: &annotations::AnnotationSet,
    replace: bool,
    forced: bool,
    types_only: bool,
    bound: usize,
) -> Import {
    let entries = |frames, virtuals| {
        convert_entries(
            info, abi, debug_file, set, replace, forced, types_only, bound, frames, virtuals,
        )
    };
    let mut import = entries(true, true);
    if !import.truncated {
        return import;
    }
    let mut left_out = Vec::new();
    let framed = info.frame_slots.values().filter(|slots| !slots.is_empty());
    let framed = if types_only { 0 } else { framed.count() };
    if framed > 0 {
        left_out.push(format!("the frame locals of {framed} functions"));
        import = entries(false, true);
    }
    let types = info.types.iter();
    let with = types.filter(|def| !def.virtuals.is_empty()).count();
    if import.truncated && with > 0 {
        left_out.push(format!("the virtual functions of {with} types"));
        import = entries(false, false);
    }
    for left_out in left_out {
        import.dropped_count += 1;
        let bytes = import.bytes;
        import.dropped.push(format!(
            "{left_out}: the import would pass its size bound with them ({bytes} bytes without)"
        ));
    }
    import
}

/// [`convert_bounded`], with the `frames` of a PDB and the `virtuals` of the
/// types or without.
#[allow(clippy::too_many_arguments)]
fn convert_entries(
    info: &DebugInfo,
    abi: &Abi,
    debug_file: &str,
    set: &annotations::AnnotationSet,
    replace: bool,
    forced: bool,
    types_only: bool,
    bound: usize,
    frames: bool,
    virtuals: bool,
) -> Import {
    let resolver = DebugResolver::of(info);
    let mut import = Import {
        edits: Vec::new(),
        bytes: 0,
        counts: HashMap::new(),
        skipped_declared: 0,
        skipped_matched: 0,
        slimmed: 0,
        dropped: Vec::new(),
        dropped_count: 0,
        truncated: false,
        bound,
        refused: Vec::new(),
    };
    // Declared and imported entries are kept unless the caller replaces
    // them. A forced import (a file that did not match the binary) also
    // keeps the entries of a debug file that was not forced (T2).
    let keep = |kind: &str, key: &str| -> Keep {
        let Some(entry) = set.get(kind, key) else {
            return Keep::Write;
        };
        let value = &entry.value;
        if replace {
            Keep::Write
        } else if value["source"] != store::DEBUG_INFO {
            Keep::Declared
        } else if forced && value["forced"] != true && value["debug_file"] != debug_file {
            Keep::Matched
        } else {
            Keep::Write
        }
    };
    // Every entry of a forced import says so, and its layouts are not
    // observed in a file of this binary.
    let mark = |value: &mut Value| {
        if !virtuals && let Some(map) = value.as_object_mut() {
            map.remove("virtuals");
            map.remove("virtual_types");
        }
        if forced {
            // Addresses in a file of another build say nothing of this one.
            if let Some(map) = value.as_object_mut() {
                map.remove("member_addresses");
            }
            value["forced"] = json!(true);
            if value.get("layout").is_some() {
                value["layout"] = json!("forced");
            }
        }
    };
    let skip = |import: &mut Import, kept: Keep| match kept {
        Keep::Declared => import.skipped_declared += 1,
        Keep::Matched => import.skipped_matched += 1,
        Keep::Write => {}
    };
    let (functions, globals) = if types_only {
        (&[][..], &[][..])
    } else {
        (&info.functions[..], &info.globals[..])
    };
    // The function a static local is of; None where several names are said.
    let mut statics: HashMap<u64, Option<(&str, u64)>> = HashMap::new();
    for function in functions {
        for local in &function.locals {
            if let Location::Static { address } = local.location {
                let of = (function.name.as_str(), function.low);
                statics
                    .entry(address)
                    .and_modify(|known| {
                        *known = (known.filter(|known| known.0 == of.0))
                            .map(|known| (known.0, known.1.min(of.1)));
                    })
                    .or_insert(Some(of));
            }
        }
    }
    // The functions identical code folding left at one address: their
    // signatures are told apart by how they pass their values.
    let mut at: HashMap<u64, Vec<Option<Vec<String>>>> = HashMap::new();
    // And the types they return.
    let mut returns: HashMap<u64, Vec<Ty>> = HashMap::new();
    // And the types of their parameters.
    let mut parameters: HashMap<u64, Vec<(Vec<&Ty>, bool)>> = HashMap::new();
    // And their names, with what each takes first where that is a pointer.
    let mut names: HashMap<u64, Vec<(&str, Option<&Ty>)>> = HashMap::new();
    for function in functions {
        let takes = (function.signature.params.first())
            .map(|(_, ty)| ty)
            .filter(|ty| matches!(ty, Ty::Pointer { .. } | Ty::Qualified { .. }));
        let named = names.entry(function.low).or_default();
        if !named.contains(&(function.name.as_str(), takes)) {
            named.push((&function.name, takes));
        }
        parameters.entry(function.low).or_default().push((
            function.signature.params.iter().map(|(_, ty)| ty).collect(),
            function.signature.variadic,
        ));
        at.entry(function.low).or_default().push(passing_classes(
            &function.signature,
            abi,
            &resolver,
        ));
        returns
            .entry(function.low)
            .or_default()
            .push(function.signature.ret());
    }
    for function in functions {
        let key = address_key(function.low);
        let kept = keep(store::SIGNATURE, &key);
        if kept != Keep::Write {
            skip(&mut import, kept);
            continue;
        }
        if import.truncated {
            import.refuse(store::SIGNATURE, &key);
            continue;
        }
        let mut value =
            store::signature_to_json(Some(&function.name), &function.signature, store::DEBUG_INFO);
        value["debug_file"] = json!(debug_file);
        mark(&mut value);
        if let Some(linkage) = &function.linkage_name {
            value["linkage_name"] = json!(linkage);
        }
        if function.assembly {
            value["assembly"] = json!(true);
        }
        if let Some(high) = function.high {
            value["end"] = json!(format!("0x{high:x}"));
        }
        // Another function's debug information at the same address (one
        // identical code folding merged with it).
        if let Some(classes) = at.get(&function.low).filter(|all| all.len() > 1) {
            value["folded"] = json!(classes.len());
            if classes
                .iter()
                .any(|other| other.is_none() || *other != classes[0])
            {
                value["folded_passing_differs"] = json!(true);
            }
            if returns
                .get(&function.low)
                .is_some_and(|all| all.iter().any(|ret| *ret != all[0]))
            {
                value["folded_return_differs"] = json!(true);
            }
            if parameters
                .get(&function.low)
                .is_some_and(|all| all.iter().any(|params| *params != all[0]))
            {
                value["folded_params_differ"] = json!(true);
            }
        }
        if let Some(named) = names.get(&function.low) {
            // The symbols' names say more only where they are more.
            let described = at.get(&function.low).map_or(0, Vec::len);
            let others = (function.other_names.iter())
                .filter(|_| function.publics.is_some_and(|publics| publics > described))
                .map(String::as_str);
            let all = named.iter().map(|(name, _)| *name).chain(others);
            if let Some(names) = one_of::different(all) {
                value["one_of_names"] = names;
            }
            if named.len() > 1 && named.len() <= one_of::MAX_NAMES {
                value["one_of"] = json!(
                    (named.iter())
                        .map(|(name, takes)| json!({
                            "name": name,
                            "takes": takes.map(store::ty_to_json),
                        }))
                        .collect::<Vec<_>>()
                );
                // A PDB lists the symbols of functions it has no record of,
                // but for a static one's.
                let known: std::collections::HashSet<String> =
                    named.iter().map(|(name, _)| one_of::plain(name)).collect();
                if (function.publics).is_some_and(|publics| {
                    publics <= described.min(one_of::MAX_NAMES)
                        && (function.other_names.iter())
                            .all(|name| known.contains(&one_of::plain(name)))
                }) {
                    value["one_of_all"] = json!(true);
                }
            }
        }
        // Every function a PDB names there has the same prototype.
        let functions = at.get(&function.low).map_or(1, Vec::len);
        if function.publics.is_some_and(|publics| publics <= functions)
            && value["folded_params_differ"] != true
            && value["folded_passing_differs"] != true
        {
            value["one_prototype"] = json!(true);
        }
        // A copy the compiler made of a source function: the prototype is
        // the source function's.
        if function.clone
            || function
                .linkage_name
                .as_deref()
                .is_some_and(store::clone_symbol)
        {
            value["clone"] = json!(true);
        }
        if function.untyped {
            value["untyped"] = json!(true);
        }
        if function.params_unpaired {
            value["params_unpaired"] = json!(true);
        }
        if let Some(records) = function.param_records {
            value["param_records"] = json!({
                "records": records,
                "parameters": function.signature.params.len(),
            });
        }
        if let Some(params) = value["params"].as_array_mut() {
            for (row, param) in params.iter_mut().zip(&function.params) {
                let location = location_json(&param.location);
                if !location.is_null() {
                    row["location"] = location;
                }
            }
        }
        let mut slots = Vec::new();
        let mut assumed = false;
        let mut lost = function.held.lost;
        let params = function.params.iter().map(|param| (param, true));
        let locals = function.locals.iter().enumerate();
        // Such a local holds its bytes, and has no name there: that nothing
        // else is ever in them is not known.
        let sharing = function.held.sharing;
        let own = params.chain(locals.map(|(at, local)| {
            let alone = match sharing {
                Sharing::Never => true,
                Sharing::Unoptimized => one_value(&local.ty, true, &resolver, 0),
                Sharing::Objects => one_value(&local.ty, false, &resolver, 0),
                Sharing::Blocks => function.held.inner.binary_search(&at).is_err(),
            };
            (local, alone)
        }));
        let held = function.held.vars.iter();
        let placed: Vec<Slot<'_>> = own
            .map(|(variable, alone)| (variable, None, alone && !variable.name.is_empty()))
            .chain(held.map(|held| (&held.var, held.bytes, false)))
            .filter(|(variable, ..)| matches!(variable.location, Location::Frame { .. }))
            .filter_map(|(variable, bytes, shown)| {
                let Some((offset, base)) = entry_slot(abi, &variable.location) else {
                    lost = true;
                    return None;
                };
                assumed |= shown && base != "cfa";
                let bytes = bytes.or_else(|| {
                    layout::size_align(&variable.ty, abi, &resolver).map(|(size, _)| size)
                });
                let end = bytes
                    .and_then(|bytes| i64::try_from(bytes).ok())
                    .map_or(i64::MAX, |bytes| offset.saturating_add(bytes.max(1)));
                Some(Slot {
                    variable,
                    offset,
                    end,
                    shown,
                })
            })
            .collect();
        // Two variables in the same bytes: the text names neither.
        let named: Vec<&Slot<'_>> = (placed.iter())
            .filter(|slot| slot.shown && !lost && !placed.iter().any(|other| slot.shares(other)))
            .collect();
        for slot in named {
            let Slot {
                variable, offset, ..
            } = slot;
            let mut row = json!({
                "offset": offset,
                "name": variable.name,
                "type": store::ty_to_json(&variable.ty),
            });
            // Its name holds while nothing takes its address.
            if matches!(sharing, Sharing::Unoptimized | Sharing::Objects) {
                row["value"] = json!(true);
            }
            slots.push(row);
        }
        if frames && functions == 1 {
            for slot in info.frame_slots.get(&function.low).into_iter().flatten() {
                slots.push(json!({
                    "offset": slot.offset,
                    "name": slot.name,
                    "type": store::ty_to_json(&slot.ty),
                }));
            }
        }
        if frames
            && functions == 1
            && let Some(Some(held)) = info.register_locals.get(&function.low)
            && held.iter().any(super::model::RegisterLocal::unread)
        {
            // Without `code_bytes` nothing is said of what the other values
            // are. The names of its own locals hold all the same.
            let own: Vec<_> = held.iter().filter(|one| !one.inlined).cloned().collect();
            if own.iter().any(|local| !local.parameter) {
                value["registers"] = super::register_locals::to_json(function.low, &own);
            }
        } else if frames
            && functions == 1
            && let Some(Some(held)) = info.register_locals.get(&function.low)
            && let Some(bytes) = function
                .high
                .and_then(|high| high.checked_sub(function.low))
        {
            value["code_bytes"] = json!(bytes);
            if !held.is_empty() {
                value["registers"] = super::register_locals::to_json(function.low, held);
            }
            // The types of what may hold an address at a place that is not in
            // `registers`: in memory, or not known.
            let mut elsewhere: Vec<Value> = Vec::new();
            for local in &function.locals {
                let registers = held
                    .iter()
                    .any(|of| of.name == local.name && !of.memory && !of.inlined);
                let word = one_value(&local.ty, true, &resolver, 0)
                    && layout::size_align(&local.ty, abi, &resolver)
                        .is_none_or(|(size, _)| size == 8);
                let ty = store::ty_to_json(&local.ty);
                if word && !registers && !elsewhere.contains(&ty) {
                    elsewhere.push(ty);
                }
            }
            if !elsewhere.is_empty() {
                value["elsewhere"] = json!(elsewhere);
            }
        }
        if !slots.is_empty() {
            value["slots"] = json!(slots);
            if assumed {
                value["slots_assume"] = json!(
                    "frame-pointer locations were converted assuming the standard prologue (push of the frame pointer, then a move of the stack pointer into it)"
                );
            }
        }
        // Locals at a frame slot are in `slots`; the rest (registers,
        // location lists) are counted only, to keep large imports small.
        if !function.locals.is_empty() {
            value["locals_count"] = json!(function.locals.len());
        }
        import.push(store::SIGNATURE, key, value);
    }
    let public = if types_only {
        &[][..]
    } else {
        &info.public_functions[..]
    };
    for function in public {
        let key = address_key(function.address);
        let kept = keep(store::PUBLIC, &key);
        if kept != Keep::Write {
            skip(&mut import, kept);
            continue;
        }
        if import.truncated {
            import.refuse(store::PUBLIC, &key);
            continue;
        }
        let mut value = json!({
            "source": store::DEBUG_INFO,
            "name": function.name,
            "linkage_name": function.linkage_name,
            "names": function.names,
            "debug_file": debug_file,
        });
        if let Some(names) = one_of::different(function.other_names.iter().map(String::as_str)) {
            value["one_of_names"] = names;
        }
        // The name states an x64 function's; what it says of a structure
        // is not used.
        if abi.name == "win64"
            && let Some(signature) = &function.signature
        {
            value["signature"] = store::signature_to_json(None, signature, store::DEBUG_INFO);
        }
        mark(&mut value);
        import.push(store::PUBLIC, key, value);
    }
    for global in placed_globals(globals, abi, &resolver) {
        let key = address_key(global.address);
        let kept = keep(store::GLOBAL, &key);
        if kept != Keep::Write {
            skip(&mut import, kept);
            continue;
        }
        if import.truncated {
            import.refuse(store::GLOBAL, &key);
            continue;
        }
        let mut value = json!({
            "source": store::DEBUG_INFO,
            "name": global.name,
            "type": store::ty_to_json(&global.ty),
            "c": c::render(&global.ty, ""),
            "debug_file": debug_file,
        });
        if let Some((size, _)) = layout::size_align(&global.ty, abi, &resolver) {
            value["size"] = json!(size);
            let vtable = global.name.contains("`vftable'");
            if let Some(room) = global.room.filter(|room| *room < size || vtable) {
                value["extent"] = json!(room);
            }
        }
        if let Some(linkage) = &global.linkage_name {
            value["linkage_name"] = json!(linkage);
        }
        if let Some(Some((name, low))) = statics.get(&global.address) {
            value["static_of"] = json!({"name": name, "address": address_key(*low)});
        }
        if global.publics > 1 {
            value["names"] = json!(global.publics);
        }
        mark(&mut value);
        import.push(store::GLOBAL, key, value);
    }
    // Types last: when the import reaches its bound, functions and globals
    // (names and prototypes) are what an agent needs first.
    for def in &info.types {
        let kind = store::def_kind_name(def.kind);
        let kept = keep(kind, &def.name);
        if kept != Keep::Write {
            skip(&mut import, kept);
            continue;
        }
        // Past the bound an enum is still converted and split: how many
        // parts it leaves out, or that it is too large to store at all,
        // is known only from that (`push` stores nothing by then).
        if import.truncated && def.kind != DefKind::Enum {
            import.refuse(kind, &def.name);
            continue;
        }
        let mut value =
            store::def_to_json(def, store::DEBUG_INFO, abi, &resolver, Some(debug_file));
        mark(&mut value);
        // An enum of thousands of constants: its enumerators past what
        // one entry holds go in parts.
        let parts = if def.kind == DefKind::Enum
            && serde_json::to_vec(&store::pack(value.clone())).map_or(usize::MAX, |b| b.len())
                > SLIM_VALUE_BYTES
        {
            store::split_enum(&def.name, &mut value, ENUM_PART_BYTES).unwrap_or_default()
        } else {
            Vec::new()
        };
        let dropped = import.dropped_count;
        let stored = import.push(kind, def.name.clone(), value);
        // Too large to store: listed as a problem; its parts with it.
        if import.dropped_count != dropped {
            continue;
        }
        // Parts only with their enum's entry: the bound left the enum out,
        // so its parts are not stored either.
        if !stored {
            for part in 1..=parts.len() as u64 {
                import.refuse(store::ENUM_PART, &store::enum_part_key(&def.name, part));
            }
            continue;
        }
        // Past the bound, the parts left are counted.
        let count = parts.len() as u64;
        for (part, value) in (1u64..).zip(parts) {
            import.push(
                store::ENUM_PART,
                store::enum_part_key(&def.name, part),
                value,
            );
        }
        // The parts of an earlier, longer enum of the name past this
        // one's: no entry counts them any more.
        if def.kind == DefKind::Enum {
            for key in store::enum_part_keys(set, &def.name, count + 1) {
                import.edits.push(Edit::remove(store::ENUM_PART, key));
            }
        }
    }
    import
}

/// The most slots of a vtable counted.
const MAX_VTABLE_SLOTS: usize = 1 << 16;

/// Says of each global how far it reaches at most ([`Global::room`]): to the
/// next symbol of the file, and for a vtable over the slots of the image that
/// hold a function's address. A PDB's type of one counts a slot more than it
/// has.
fn give_room<'d, R: object::ReadRef<'d>>(info: &mut DebugInfo, image: &object::File<'d, R>) {
    use object::ObjectSection;
    let mut placed = std::mem::take(&mut info.symbols);
    placed.extend(info.functions.iter().map(|function| function.low));
    placed.extend(
        info.public_functions
            .iter()
            .map(|function| function.address),
    );
    placed.extend(info.globals.iter().map(|global| global.address));
    placed.sort_unstable();
    placed.dedup();
    let code: Vec<(u64, u64)> = image
        .sections()
        .filter(|section| section.kind() == object::SectionKind::Text)
        .map(|section| (section.address(), section.size()))
        .collect();
    let slot = if image.is_64() { 8 } else { 4 };
    let slots = |address: u64, room: Option<u64>| -> Option<u64> {
        let section = image.sections().find(|section| {
            address
                .checked_sub(section.address())
                .is_some_and(|at| at < section.size())
        })?;
        let left = section.size() - (address - section.address());
        let bytes = room.unwrap_or(left).min(left);
        let bytes = bytes.min((MAX_VTABLE_SLOTS * slot) as u64);
        let data = section.data_range(address, bytes).ok()??;
        let functions = data.chunks_exact(slot).take_while(|value| {
            let mut number = [0; 8];
            for (at, byte) in value.iter().enumerate() {
                let at = if image.is_little_endian() {
                    at
                } else {
                    slot - 1 - at
                };
                number[at] = *byte;
            }
            let value = u64::from_le_bytes(number);
            (code.iter())
                .any(|(start, size)| value.checked_sub(*start).is_some_and(|at| at < *size))
        });
        Some((functions.count() * slot) as u64)
    };
    for global in &mut info.globals {
        let next = placed.partition_point(|address| *address <= global.address);
        let room = placed.get(next).map(|next| next - global.address);
        global.room = match global.name.contains("`vftable'") {
            true => Some(slots(global.address, room).unwrap_or(0)),
            false => room,
        };
    }
}

/// The globals to store, one for each address: of several records there the
/// first whose type has a size. `publics` of it is how many different names
/// the debug information gives the place (at least the names of its own
/// records); where the records give it different types it has none, since
/// which of them the code means is not known.
fn placed_globals(globals: &[Global], abi: &Abi, resolver: &dyn Resolver) -> Vec<Global> {
    let sized = |global: &Global| {
        layout::size_align(&global.ty, abi, resolver).is_some_and(|(size, _)| size > 0)
    };
    let mut at: HashMap<u64, usize> = HashMap::new();
    let mut groups: Vec<Vec<&Global>> = Vec::new();
    for global in globals {
        let group = *at.entry(global.address).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[group].push(global);
    }
    groups
        .into_iter()
        .map(|group| {
            let chosen = (group.iter().find(|global| sized(global))).unwrap_or(&group[0]);
            let mut placed = (*chosen).clone();
            if group.len() == 1 {
                return placed;
            }
            // `x` beside `ns::x` is one variable, by a record with its scope
            // and one without.
            let mut names: Vec<&str> = group.iter().map(|global| global.name.as_str()).collect();
            names.sort_unstable();
            names.dedup();
            let part_of = |short: &str, long: &str| {
                long.strip_suffix(short)
                    .is_some_and(|scope| scope.ends_with("::"))
            };
            let own = names
                .iter()
                .filter(|name| !names.iter().any(|other| part_of(name, other)))
                .count();
            if let Some(whole) = names.iter().find(|other| part_of(&placed.name, other)) {
                placed.name = (*whole).to_owned();
            }
            placed.publics = placed.publics.max(own);
            for global in &group {
                placed.linkage_name = placed.linkage_name.or_else(|| global.linkage_name.clone());
                placed.publics = placed.publics.max(global.publics);
                placed.room = match (placed.room, global.room) {
                    (Some(one), Some(other)) => Some(one.min(other)),
                    (one, other) => one.or(other),
                };
            }
            if group
                .iter()
                .any(|global| sized(global) && *unqualified(&global.ty) != *unqualified(&placed.ty))
            {
                placed.ty = Ty::Unknown {
                    reason: "the debug information gives the place several types".to_owned(),
                    size: None,
                };
            }
            placed
        })
        .collect()
}

/// `ty` without the qualifiers around it.
fn unqualified(ty: &Ty) -> &Ty {
    match ty {
        Ty::Qualified { ty, .. } => unqualified(ty),
        ty => ty,
    }
}

/// The last component of a shown debug-file path: what the stored record
/// keeps of it. Both separators count, so a Windows path read elsewhere
/// is cut too.
fn stored_file_name(shown: &str) -> String {
    shown
        .rsplit(['/', '\\'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(shown)
        .to_owned()
}

/// What [`convert`] does with an entry the set already holds.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Keep {
    Write,
    /// Declared or imported, and not replaced.
    Declared,
    /// From a debug file that matched; the import is forced.
    Matched,
}

/// Do two identities name the same build?
fn matches(binary: &DebugIdentity, file: &DebugIdentity, format: &str) -> Result<(), String> {
    if format == "pdb" {
        return match (binary.pdb_guid, file.pdb_guid) {
            (Some(a), Some(b)) if a == b => match (binary.pdb_age, file.pdb_age) {
                (Some(a), Some(b)) if a == b => Ok(()),
                (a, b) => Err(format!(
                    "the PDB GUID matches but the age differs (binary {a:?}, PDB {b:?})"
                )),
            },
            (None, _) => {
                Err("the PE has no CodeView (RSDS) record to match a PDB against".to_owned())
            }
            (_, None) => Err("the PDB has no GUID".to_owned()),
            _ => Err("the PDB GUID differs from the PE's CodeView record".to_owned()),
        };
    }
    match (&binary.build_id, &file.build_id) {
        (Some(a), Some(b)) if a == b => Ok(()),
        (Some(_), Some(_)) => Err("the build IDs differ".to_owned()),
        (None, _) => Err("the binary has no build ID to match against".to_owned()),
        (_, None) => Err("the debug file has no build ID".to_owned()),
    }
}

/// Read the debug file, check it against the binary and import it.
pub fn load_debug_info(session: &Session<'_>, request: &Load, writer: &Writer) -> Result<Value> {
    load_debug_info_with_display(session, request, writer, None)
}

/// Use a request-scoped pinned byte source while recording the admitted path
/// in replies and durable debug-file provenance.
pub fn load_debug_info_with_display(
    session: &Session<'_>,
    request: &Load,
    writer: &Writer,
    displayed_path: Option<&Path>,
) -> Result<Value> {
    let started = Instant::now();
    let target: Target = match tools::target(session)? {
        Ok(target) => target,
        Err(answer) => return Ok(answer),
    };
    // The files are read, checked and converted to the debug model in
    // this block; their bytes are freed before the import is converted
    // and written.
    let (info, file_identity, extra_problems, size, sha256, path_shown, own, binary) = {
        // ELF files are read in the ranges their headers and DWARF sections
        // occupy (a cache of file reads), not whole.
        let binary_file = open_cached(&target.path)?;
        let (binary, pdb_path) = binary_identity(&binary_file);
        let (debug_path, path_shown, own) = match &request.path {
            Some(path) => (
                path.as_path(),
                displayed_path.unwrap_or(path).display().to_string(),
                false,
            ),
            None => (
                target.path.as_path(),
                "(the binary itself)".to_owned(),
                true,
            ),
        };
        let (sha256, size, head) = digest_file(debug_path)?;
        let limits = DebugLimits::default();
        let is_pdb = head.starts_with(b"Microsoft C/C++ ");
        let (info, file_identity, extra_problems) = if is_pdb {
            let bytes = &read_file(debug_path)?;
            if target.format != "pe" {
                return Ok(json!({
                    "status": "unsupported",
                    "binary_id": session.binary_id,
                    "message": format!("a PDB describes a PE image; this binary is {}", target.format),
                }));
            }
            let file_identity = match pdb::identity(bytes) {
                Ok(identity) => identity,
                Err(message) => {
                    return Ok(json!({
                        "status": if message.starts_with("unsupported") { "unsupported" } else { "failed" },
                        "binary_id": session.binary_id,
                        "path": path_shown,
                        "message": message,
                    }));
                }
            };
            if !request.force
                && !request.types_only
                && let Err(reason) = matches(&binary, &file_identity, "pdb")
            {
                return Ok(refused(
                    session,
                    &path_shown,
                    &sha256,
                    &binary,
                    &file_identity,
                    &reason,
                    pdb_path,
                ));
            }
            let layout = object::File::parse(&binary_file).ok().map(|file| {
                let base = file.relative_address_base();
                pdb::PeLayout {
                    image_base: base,
                    sections: file
                        .sections()
                        .map(|section| {
                            (
                                section.address().saturating_sub(base) as u32,
                                section.size() as u32,
                            )
                        })
                        .collect(),
                }
            });
            let machine = match target.architecture.as_str() {
                "x86_64" => pdb::Machine::X64,
                "aarch64" => pdb::Machine::Arm64,
                "x86" | "i386" | "i686" => pdb::Machine::X86,
                _ => pdb::Machine::Other,
            };
            let mut info = pdb::read(bytes, layout.as_ref(), machine, &limits);
            if let Ok(image) = object::File::parse(&binary_file) {
                give_room(&mut info, &image);
            }
            // A file of another build says nothing of this one's frames.
            info.frame_slots = if matches(&binary, &file_identity, "pdb").is_err() {
                info.register_locals.clear();
                Default::default()
            } else {
                let frames = std::mem::take(&mut info.frames);
                let resolver = DebugResolver::of(&info);
                super::frame_slots::place(frames, &binary_file, &|ty| {
                    layout::size_align(ty, &Abi::WIN64, &resolver).map(|(size, _)| size)
                })
            };
            (info, file_identity, Vec::new())
        } else if head.starts_with(b"\x7fELF") {
            if target.format != "elf" {
                return Ok(json!({
                    "status": "unsupported",
                    "binary_id": session.binary_id,
                    "message": format!("an ELF debug file describes an ELF image; this binary is {}", target.format),
                }));
            }
            let separate;
            let file = if own {
                &binary_file
            } else {
                separate = open_cached(debug_path)?;
                &separate
            };
            let elf = match elf_dwarf(file) {
                Ok(elf) => elf,
                Err(error) => {
                    return Ok(json!({
                        "status": "failed",
                        "binary_id": session.binary_id,
                        "path": path_shown,
                        "message": format!("{error:#}"),
                    }));
                }
            };
            let file_identity = DebugIdentity {
                build_id: elf.build_id.clone(),
                ..Default::default()
            };
            if !own
                && !request.force
                && !request.types_only
                && let Err(reason) = matches(&binary, &file_identity, "dwarf")
            {
                return Ok(refused(
                    session,
                    &path_shown,
                    &sha256,
                    &binary,
                    &file_identity,
                    &reason,
                    None,
                ));
            }
            if !elf.sections.contains_key(".debug_info") {
                return Ok(json!({
                    "status": "not_found",
                    "binary_id": session.binary_id,
                    "path": path_shown,
                    "message": "the file has no .debug_info section (stripped, or the debug info is in a separate file: pass its path)",
                    "problems": elf.problems,
                }));
            }
            let get = |name: &str| elf.sections.get(name).map(|data| &**data);
            let sections = dwarf::Sections {
                info: get(".debug_info"),
                abbrev: get(".debug_abbrev"),
                str: get(".debug_str"),
                line_str: get(".debug_line_str"),
                str_offsets: get(".debug_str_offsets"),
                addr: get(".debug_addr"),
                ranges: get(".debug_ranges"),
                rnglists: get(".debug_rnglists"),
                types: get(".debug_types"),
                loc: get(".debug_loc"),
                loclists: get(".debug_loclists"),
                at_zero: &elf.at_zero,
            };
            let mut info = dwarf::read(&sections, elf.little_endian, elf.arch, &limits);
            if let Ok(image) = object::File::parse(file) {
                use object::ObjectSymbol;
                let placed = image.symbols().filter(|symbol| {
                    symbol.is_definition()
                        && matches!(
                            symbol.kind(),
                            object::SymbolKind::Data | object::SymbolKind::Text
                        )
                });
                info.symbols.extend(placed.map(|symbol| symbol.address()));
                give_room(&mut info, &image);
            }
            // The code is the binary's: a separate debug file has none.
            let image = object::File::parse(&binary_file).ok();
            let image = image.filter(|_| own || matches(&binary, &file_identity, "dwarf").is_ok());
            for function in &mut info.functions {
                if function.held.sharing == Sharing::Unoptimized
                    && !image
                        .as_ref()
                        .is_some_and(|image| has_frame_pointer(image, function.low))
                {
                    function.held.sharing = Sharing::Objects;
                }
            }
            (info, file_identity, elf.problems)
        } else {
            return Ok(json!({
                "status": "unsupported",
                "binary_id": session.binary_id,
                "path": path_shown,
                "message": "the file is neither a PDB (MSF 7.0) nor an ELF with DWARF; Mach-O dSYM bundles and other formats are not read",
            }));
        };
        (
            info,
            file_identity,
            extra_problems,
            size,
            sha256,
            path_shown,
            own,
            binary,
        )
    };
    let read_ms = started.elapsed().as_millis() as u64;
    let identity_check = if own {
        json!({"result": "same_file"})
    } else {
        match matches(&binary, &file_identity, info.format) {
            Ok(()) => json!({"result": "match"}),
            Err(reason) => json!({"result": "forced", "reason": reason}),
        }
    };
    let set = load(session.root, session.binary_id)?;
    let forced = identity_check["result"] == "forced";
    let import = convert(
        &info,
        &target.abi,
        store::debug_ref(&sha256),
        &set,
        request.replace,
        forced,
        request.types_only,
    );
    let truncation = import.truncation();
    let mut problems: Vec<String> = extra_problems;
    // Entries not stored come first: they are cut from the shown list
    // last.
    if let Some((_, line)) = &truncation {
        problems.push(line.clone());
    }
    problems.extend(import.dropped.iter().cloned());
    problems.extend(info.problems.iter().cloned());
    problems.truncate(MAX_SHOWN_PROBLEMS);
    let partial =
        info.is_partial() || import.truncated || import.dropped_count > 0 || !problems.is_empty();
    let counts = json!({
        "types": info.types.len(),
        "functions": info.functions.len(),
        "globals": info.globals.len(),
        "public_functions": info.public_functions.len(),
        "variables": info.functions.iter().map(|f| f.params.len() + f.locals.len()).sum::<usize>(),
        "units": info.units,
        "units_failed": info.units_failed,
        "names_cut": info.names_cut,
    });
    // A types-only import of a file already imported in full leaves its
    // names, signatures and globals in the store: the record still says
    // they were taken.
    let types_only = request.types_only
        && set
            .get(store::DEBUG_FILE, &sha256)
            .is_none_or(|earlier| earlier.value["types_only"] == true);
    // The stored record names the file, not where it lay on this host (E2):
    // the SHA-256 identifies it, and the operator supplies the path again
    // to read it again. The reply below still shows the path given.
    let mut file_entry = json!({
        "path": stored_file_name(&path_shown),
        "size": size,
        "sha256": sha256,
        "format": info.format,
        "version": info.version,
        "identity": identity_json(&file_identity),
        "binary_identity": identity_json(&binary),
        "match": identity_check,
        "forced": (request.force || request.types_only) && identity_check["result"] == "forced",
        // Only the types were taken: the file's names, signatures and
        // globals are not in the store, so the file does not count as
        // loaded (symbols.rs).
        "types_only": types_only,
        "counts": counts,
        "partial": partial,
        "problem_count": info.problem_count + import.dropped_count + usize::from(truncation.is_some()),
        "problems": problems,
    });
    // Kept with the record: a later lookup that finds nothing says what the
    // bound left out (store::partial_imports).
    if let Some((kinds, _)) = &truncation {
        file_entry["not_stored"] = kinds.clone();
    }
    let imported: serde_json::Map<String, Value> = import
        .counts
        .iter()
        .map(|(kind, count)| (kind.trim_start_matches("type.").to_owned(), json!(count)))
        .collect();
    let mut answer = json!({
        "binary_id": session.binary_id,
        "debug_file": file_entry,
        "imported": imported,
        "read_ms": read_ms,
        "source": if forced {
            "debug_info_forced: metadata of the file named, which did not match this binary; every entry is marked forced"
        } else {
            "debug_info: observed metadata of the file named, matched to this binary by its identity"
        },
    });
    answer["debug_file"]["path"] = json!(path_shown);
    if import.skipped_matched > 0 {
        answer["skipped_matched"] = json!(import.skipped_matched);
        answer["skipped_matched_note"] = json!(
            "Entries from a debug file that matched this binary were kept; pass replace true to overwrite them with this forced import."
        );
    }
    if import.skipped_declared > 0 {
        answer["skipped_declared"] = json!(import.skipped_declared);
        answer["skipped_note"] = json!(
            "Entries a user or an agent declared were kept; pass replace true to overwrite them with the debug file's."
        );
    }
    if import.slimmed > 0 {
        answer["slimmed"] = json!(import.slimmed);
    }
    if let Some((kinds, line)) = truncation {
        answer["truncated"] = json!(line);
        answer["not_stored"] = kinds;
    }
    if request.types_only {
        answer["types_only"] = json!(
            "Only type definitions were imported: no signature, variable or global, since those name addresses of the build the file describes."
        );
    }
    // A PDB keeps one name for the functions identical code folding
    // merged: a fold is not seen. Said once, of the file, for every entry
    // it gives (store::folds_unseen).
    if info.format == "pdb" {
        file_entry["folds_unseen"] = json!(true);
        // At addresses of the build the file describes.
        if !request.types_only && !forced {
            file_entry["short_literals"] = store::short_literals_value(&info.short_literals);
        }
    }
    if (request.force || request.types_only) && identity_check["result"] == "forced" {
        answer["forced"] = json!(if request.types_only {
            "The identity did not match; the types come from another build. Their layouts may not describe this binary."
        } else {
            "The identity did not match; the caller forced the import. Names and types may not describe this binary."
        });
    }
    if request.dry_run {
        answer["status"] = json!(if partial { "partial" } else { "checked" });
        answer["message"] = json!("dry run: nothing was stored");
        return Ok(answer);
    }
    // The debug model is not needed to write the import.
    drop(info);
    let mut edits = import.edits;
    edits.push(Edit::set(store::DEBUG_FILE, sha256.clone(), file_entry));
    edits.push(Edit::set(
        store::CONFIG,
        store::CONFIG_KEY,
        store::config_value(
            &target.abi,
            target.platform,
            &target.format,
            &target.architecture,
        ),
    ));
    let applied = annotations::apply(
        session.root,
        session.binary_id,
        &edits,
        &tools::options(writer),
    )?;
    let (status, revision) = match &applied {
        Applied::Applied { revision, .. } => {
            (if partial { "partial" } else { "applied" }, *revision)
        }
        Applied::Unchanged { revision, .. } => ("unchanged", *revision),
        Applied::Rejected { revision, errors } => {
            answer["errors"] = json!(
                errors
                    .iter()
                    .take(MAX_SHOWN_PROBLEMS)
                    .map(|error| json!({"index": error.index, "message": error.message}))
                    .collect::<Vec<_>>()
            );
            ("failed", *revision)
        }
        Applied::Conflict { revision, .. } => ("conflict", *revision),
    };
    answer["status"] = json!(status);
    answer["revision"] = json!(revision);
    answer["total_ms"] = json!(started.elapsed().as_millis() as u64);
    answer["next"] = json!(
        "decompile now shows the debug file's names, prototypes, locals and field accesses where they match exactly; types lists what was imported; remove_types with debug_file removes it."
    );
    Ok(answer)
}

fn refused(
    session: &Session<'_>,
    path: &str,
    sha256: &str,
    binary: &DebugIdentity,
    file: &DebugIdentity,
    reason: &str,
    pdb_path: Option<String>,
) -> Value {
    let mut answer = json!({
        "status": "refused",
        "binary_id": session.binary_id,
        "path": path,
        "sha256": sha256,
        "reason": reason,
        "binary_identity": identity_json(binary),
        "file_identity": identity_json(file),
        "message": "The debug file does not match this binary, so nothing was imported. Pass force true to import it anyway; the import is then marked forced.",
    });
    if let Some(pdb_path) = pdb_path {
        answer["binary_pdb_path"] = json!(pdb_path);
    }
    answer
}

#[cfg(test)]
mod section_budget_tests {
    use super::*;

    /// TP-M1: compressed DWARF sections are admitted against a ratio and a
    /// total before anything is reserved for them.
    #[test]
    fn compressed_sections_are_charged_before_decompression() {
        const MIB: u64 = 1024 * 1024;
        let mut total = 0;
        let mut problems = Vec::new();
        // A real section: 40 MiB from 8 MiB.
        assert!(admit_section(
            ".debug_info",
            true,
            8 * MIB,
            40 * MIB,
            &mut total,
            &mut problems
        ));
        // Zeros: 1 GiB claimed from 256 KiB.
        assert!(!admit_section(
            ".debug_str",
            true,
            256 * 1024,
            1024 * MIB,
            &mut total,
            &mut problems
        ));
        // Small sections are read whatever their ratio.
        assert!(admit_section(
            ".debug_abbrev",
            true,
            16,
            64 * 1024,
            &mut total,
            &mut problems
        ));
        // Stored sections are not charged.
        assert!(admit_section(
            ".debug_line",
            false,
            900 * MIB,
            900 * MIB,
            &mut total,
            &mut problems
        ));
        // Nine sections that each pass the ratio stop at the total.
        let admitted = (0..9)
            .filter(|_| {
                admit_section(
                    ".debug_ranges",
                    true,
                    4 * MIB,
                    200 * MIB,
                    &mut total,
                    &mut problems,
                )
            })
            .count();
        assert_eq!(admitted, 4);
        assert!(total <= MAX_DWARF_TOTAL_BYTES);
        assert_eq!(problems.len(), 6, "{problems:?}");
    }

    /// TP-M1, from the fuzzer: a 704-byte ELF whose SHF_COMPRESSED
    /// `.debug_info` declares 268,435,533 uncompressed bytes, which the
    /// decompressor reserved before reading a byte.
    #[test]
    fn a_fuzzed_compressed_section_claim_is_refused() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/fuzz/dwarf-compressed-claim.debug");
        let dwarf = open_cached(&path).and_then(|file| {
            let dwarf = elf_dwarf(&file)?;
            Ok((dwarf.sections.contains_key(".debug_info"), dwarf.problems))
        });
        let (kept, problems) = dwarf.unwrap();
        assert!(!kept);
        assert!(
            problems
                .iter()
                .any(|problem| problem.contains(".debug_info claims 268435533 bytes")),
            "{problems:?}"
        );
        assert_eq!(max_expansion(0), 65_536);
        assert_eq!(max_expansion(usize::MAX), u64::MAX);
    }

    /// T2: a forced import marks every entry it writes and leaves the
    /// entries of a matched debug file in place.
    #[test]
    fn an_import_past_its_bound_counts_what_it_did_not_store() {
        use crate::types::model::{Abi, DefKind, Function, Global, Signature, Ty, TypeDef};
        let int = Ty::Base {
            name: "int".into(),
            size: 4,
            encoding: crate::types::model::Encoding::Signed,
        };
        let function = |at: u64| Function {
            name: format!("f_{at:x}"),
            linkage_name: None,
            low: at,
            high: Some(at + 0x10),
            signature: Signature {
                ret: Some(int.clone()),
                ..Default::default()
            },
            params: Vec::new(),
            locals: Vec::new(),
            external: true,
            clone: false,
            untyped: false,
            params_unpaired: false,
            param_records: None,
            publics: None,
            other_names: Vec::new(),
            assembly: false,
            held: Default::default(),
        };
        let global = |at: u64| Global {
            name: format!("g_{at:x}"),
            linkage_name: None,
            address: at,
            ty: int.clone(),
            publics: 0,
            room: None,
        };
        let typedef = |name: &str| {
            let mut def = TypeDef::new(DefKind::Typedef, name);
            def.target = Some(int.clone());
            def
        };
        let info = DebugInfo {
            functions: vec![function(0x1000), function(0x2000), function(0x3000)],
            globals: vec![global(0x8000), global(0x8008)],
            types: vec![
                typedef("t_one"),
                typedef("t_two"),
                TypeDef::new(DefKind::Struct, "s_one"),
            ],
            ..Default::default()
        };
        let debug_file = "d".repeat(16);
        let mut set = annotations::AnnotationSet::default();
        let whole = convert(
            &info,
            &Abi::SYSV_X86_64,
            &debug_file,
            &set,
            false,
            false,
            false,
        );
        assert!(whole.truncation().is_none());
        assert!(whole.not_stored().is_empty());
        assert_eq!(whole.edits.len(), 8);
        // A bound the first entry fills: the rest is counted per kind,
        // none of it stored.
        let Edit::Set { key, value, .. } = &whole.edits[0] else {
            panic!("{:?}", whole.edits[0]);
        };
        let one = serde_json::to_vec(value).unwrap().len() + key.len() + 64;
        let cut = convert_bounded(
            &info,
            &Abi::SYSV_X86_64,
            &debug_file,
            &set,
            false,
            false,
            false,
            one,
        );
        assert_eq!(cut.edits.len(), 1);
        let (kinds, line) = cut.truncation().unwrap();
        assert_eq!(
            kinds,
            json!({"function_signature": 2, "global": 2, "typedef": 2, "struct": 1})
        );
        assert!(
            line.contains("not stored: ")
                && line.contains("2 function_signature")
                && line.contains("2 typedef")
                && line.contains("1 struct"),
            "{line}"
        );
        // An entry a user declared is kept, not counted as left out.
        set.insert_for_tests(
            store::TYPEDEF,
            "t_two",
            annotations::Entry {
                value: json!({"source": "declared", "target": "int"}),
                by: annotations::Source::Agent,
                author: None,
                time_ms: 0,
                revision: 1,
            },
        );
        let cut = convert_bounded(
            &info,
            &Abi::SYSV_X86_64,
            &debug_file,
            &set,
            false,
            false,
            false,
            1,
        );
        assert!(cut.edits.is_empty());
        assert_eq!(cut.skipped_declared, 1);
        assert_eq!(
            cut.truncation().unwrap().0,
            json!({"function_signature": 3, "global": 2, "typedef": 1, "struct": 1})
        );
    }

    /// The frame locals of a PDB take only what the bound leaves: where the
    /// import fits without them, every type and prototype is stored.
    #[test]
    fn frame_locals_take_no_room_from_the_types() {
        use crate::types::model::{Abi, DefKind, FrameSlot, Function, Signature, Ty, TypeDef};
        let int = Ty::Base {
            name: "int".into(),
            size: 4,
            encoding: crate::types::model::Encoding::Signed,
        };
        let slot = |offset: i64| FrameSlot {
            name: format!("local_of_the_frame_{offset}"),
            ty: int.clone(),
            offset: -offset,
        };
        let mut info = DebugInfo {
            functions: vec![Function {
                name: "framed".into(),
                linkage_name: None,
                low: 0x1000,
                high: Some(0x1010),
                signature: Signature {
                    ret: Some(int.clone()),
                    ..Default::default()
                },
                params: Vec::new(),
                locals: Vec::new(),
                external: true,
                clone: false,
                untyped: false,
                params_unpaired: false,
                param_records: None,
                publics: None,
                other_names: Vec::new(),
                assembly: false,
                held: Default::default(),
            }],
            types: vec![
                TypeDef::new(DefKind::Struct, "s_one"),
                TypeDef::new(DefKind::Struct, "s_two"),
            ],
            ..Default::default()
        };
        let set = annotations::AnnotationSet::default();
        let within = |info: &DebugInfo, bound| {
            convert_bounded(
                info,
                &Abi::WIN64,
                &"d".repeat(16),
                &set,
                false,
                false,
                false,
                bound,
            )
        };
        let slots = |import: &Import| {
            import
                .edits
                .iter()
                .any(|edit| matches!(edit, Edit::Set { value, .. } if !store::unpack(value)["slots"].is_null()))
        };
        let plain = within(&info, usize::MAX);
        info.frame_slots
            .insert(0x1000, (1..20).map(|n| slot(n * 8)).collect());
        let whole = within(&info, usize::MAX);
        assert!(slots(&whole) && whole.bytes > plain.bytes);
        assert!(whole.dropped.is_empty(), "{:?}", whole.dropped);
        for bound in [plain.bytes, (plain.bytes + whole.bytes) / 2] {
            let import = within(&info, bound);
            assert!(!slots(&import) && import.not_stored().is_empty());
            assert_eq!(import.edits.len(), plain.edits.len());
            assert!(
                import.dropped[0].starts_with("the frame locals of 1 functions"),
                "{:?}",
                import.dropped
            );
        }
    }

    /// An enum too long for one entry goes in parts. Past the bound, the
    /// parts of an enum left out are counted with it, and the parts of a
    /// stored enum the bound cut are counted alone; an earlier, longer enum
    /// of the name loses the parts past this one's only where this one is
    /// stored.
    #[test]
    fn the_parts_of_an_enum_past_the_bound_are_counted_as_not_stored() {
        use crate::types::model::{Abi, DefKind, TypeDef};
        let mut def = TypeDef::new(DefKind::Enum, "e_long");
        def.size = Some(4);
        def.enumerators = (0..4000)
            .map(|i| (format!("e_long_enumerator_with_a_long_name_{i:05}"), i))
            .collect();
        let info = DebugInfo {
            types: vec![def],
            ..Default::default()
        };
        let debug_file = "d".repeat(16);
        let mut set = annotations::AnnotationSet::default();
        let bounded = |set: &annotations::AnnotationSet, bound: usize| {
            convert_bounded(
                &info,
                &Abi::SYSV_X86_64,
                &debug_file,
                set,
                false,
                false,
                false,
                bound,
            )
        };
        let whole = bounded(&set, usize::MAX);
        assert!(whole.truncation().is_none());
        let parts = whole
            .edits
            .iter()
            .filter(|edit| matches!(edit, Edit::Set { kind, .. } if *kind == store::ENUM_PART))
            .count();
        assert!(parts >= 2, "{parts}");
        assert_eq!(whole.edits.len(), parts + 1);
        // An earlier enum of the name, with a part past this one's.
        let stale = store::enum_part_key("e_long", parts as u64 + 1);
        set.insert_for_tests(
            store::ENUM_PART,
            &stale,
            annotations::Entry {
                value: json!({"source": store::DEBUG_INFO, "enumerators": []}),
                by: annotations::Source::Agent,
                author: None,
                time_ms: 0,
                revision: 1,
            },
        );
        let removes = |import: &Import| -> Vec<String> {
            import
                .edits
                .iter()
                .filter_map(|edit| match edit {
                    Edit::Remove { key, .. } => Some(key.clone()),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(removes(&bounded(&set, usize::MAX)), vec![stale.clone()]);
        // The enum left out: it and its parts are counted, and the earlier
        // enum keeps its parts.
        let cut = bounded(&set, 1);
        assert!(cut.edits.is_empty(), "{:?}", cut.edits.len());
        assert_eq!(
            cut.truncation().unwrap().0,
            json!({"enum": 1, "enum_part": parts})
        );
        // The enum stored, its parts not: the parts alone are counted, and
        // the earlier enum's part past them goes.
        let Edit::Set { key, value, .. } = &whole.edits[0] else {
            panic!("{:?}", whole.edits[0]);
        };
        let one = serde_json::to_vec(value).unwrap().len() + key.len() + 64;
        let cut = bounded(&set, one);
        assert_eq!(cut.truncation().unwrap().0, json!({"enum_part": parts}));
        assert_eq!(removes(&cut), vec![stale]);

        // Several long enums, all past the bound from the first one on:
        // each counts with all its parts, not only the one that met the
        // bound.
        let named = |name: &str| {
            let mut def = info.types[0].clone();
            def.name = name.to_owned();
            def
        };
        let convert_all = |types: Vec<TypeDef>, bound: usize| {
            let info = DebugInfo {
                types,
                ..Default::default()
            };
            convert_bounded(
                &info,
                &Abi::SYSV_X86_64,
                &debug_file,
                &annotations::AnnotationSet::default(),
                false,
                false,
                false,
                bound,
            )
        };
        let three = || vec![named("e_long"), named("e_more"), named("e_next")];
        assert_eq!(
            convert_all(three(), 1).truncation().unwrap().0,
            json!({"enum": 3, "enum_part": 3 * parts})
        );
        // The first head stored, everything after it left out.
        assert_eq!(
            convert_all(three(), one).truncation().unwrap().0,
            json!({"enum": 2, "enum_part": 3 * parts})
        );
        // A second definition of a name, stored or left out, is not
        // counted again.
        let twice = || vec![named("e_long"), named("e_long")];
        assert_eq!(
            convert_all(twice(), 1).truncation().unwrap().0,
            json!({"enum": 1, "enum_part": parts})
        );
        let stored_then_refused = convert_all(twice(), one);
        assert_eq!(
            stored_then_refused.truncation().unwrap().0,
            json!({"enum_part": parts})
        );
        // Past the bound, an enum too large to store at all is still a
        // problem of its own, and neither it nor parts of it are counted.
        let mut huge = TypeDef::new(DefKind::Enum, "e_huge");
        huge.size = Some(4);
        huge.enumerators = vec![("h".repeat(2 * SLIM_VALUE_BYTES), 0)];
        let cut = convert_all(vec![named("e_long"), huge], 1);
        assert_eq!(cut.dropped_count, 1);
        assert_eq!(
            cut.truncation().unwrap().0,
            json!({"enum": 1, "enum_part": parts})
        );
    }

    /// icf.dll (MSVC /O2 /Zi, /OPT:ICF): twelve pairs of identical
    /// functions, each pair folded to one address; the PDB lists all 24.
    /// Past the bound, a function whose address another of its pair stored
    /// is not counted as not stored: what is counted is the addresses with
    /// no signature.
    #[test]
    fn an_import_past_its_bound_counts_keys_left_without_an_entry() {
        let bytes = fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/types/pdb/icf.pdb"),
        )
        .unwrap();
        let info = pdb::read(&bytes, None, pdb::Machine::X64, &DebugLimits::default());
        let folded = info
            .functions
            .iter()
            .filter(|f| f.name.starts_with("fold_"))
            .count();
        let addresses: std::collections::BTreeSet<String> =
            info.functions.iter().map(|f| address_key(f.low)).collect();
        assert_eq!(folded, 24);
        assert_eq!(addresses.len(), 13, "{addresses:?}");
        let set = annotations::AnnotationSet::default();
        let debug_file = "d".repeat(16);
        let whole = convert(&info, &Abi::WIN64, &debug_file, &set, false, false, false);
        assert!(whole.truncation().is_none());
        // A bound half the signatures fill.
        let sizes: Vec<usize> = whole
            .edits
            .iter()
            .map(|edit| match edit {
                Edit::Set { key, value, .. } => {
                    serde_json::to_vec(value).unwrap().len() + key.len() + 64
                }
                other => panic!("{other:?}"),
            })
            .collect();
        let bound: usize = sizes[..sizes.len() / 4].iter().sum();
        let cut = convert_bounded(
            &info,
            &Abi::WIN64,
            &debug_file,
            &set,
            false,
            false,
            false,
            bound,
        );
        let stored: std::collections::BTreeSet<&str> = cut
            .edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Set { kind, key, .. } if kind == store::SIGNATURE => Some(key.as_str()),
                _ => None,
            })
            .collect();
        let absent = addresses
            .iter()
            .filter(|key| !stored.contains(key.as_str()))
            .count();
        let refused = info.functions.len()
            - cut
                .edits
                .iter()
                .filter(|edit| matches!(edit, Edit::Set { kind, .. } if kind == store::SIGNATURE))
                .count();
        assert!(absent > 0 && refused > absent, "{absent} {refused}");
        let (kinds, line) = cut.truncation().unwrap();
        assert_eq!(kinds["function_signature"], absent, "{line}");
        assert!(
            line.contains(&format!("not stored: {absent} function_signature")),
            "{line}"
        );
        // Counter-case, folds made by hand: two functions at 0x1000, then
        // one at 0x2000, under a bound the first fills. The second at
        // 0x1000 is refused, but its address has a signature: one
        // address is not stored, not two entries.
        let one = |name: &str, at: u64| {
            let mut function = info.functions[0].clone();
            function.name = name.to_owned();
            function.low = at;
            function
        };
        let hand = DebugInfo {
            functions: vec![one("p", 0x1000), one("q", 0x1000), one("r", 0x2000)],
            ..Default::default()
        };
        let first = convert(&hand, &Abi::WIN64, &debug_file, &set, false, false, false);
        let Edit::Set { key, value, .. } = &first.edits[0] else {
            panic!("{:?}", first.edits[0]);
        };
        let bound = serde_json::to_vec(value).unwrap().len() + key.len() + 64;
        let cut = convert_bounded(
            &hand,
            &Abi::WIN64,
            &debug_file,
            &set,
            false,
            false,
            false,
            bound,
        );
        assert_eq!(cut.edits.len(), 1);
        assert_eq!(
            cut.truncation().unwrap().0,
            json!({"function_signature": 1})
        );
    }

    /// A lookup that finds nothing in a store whose debug-file import was
    /// cut (c_gcc_dwarf4_O0.elf, GCC, under a bound of 1 byte) says which
    /// import, and what it did not store of the kinds asked; after a whole
    /// import it does not.
    #[test]
    fn a_lookup_that_finds_nothing_names_the_import_the_bound_cut() {
        use crate::{annotations::Source, lookup, strings::fixtures::Scratch};
        let elf = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/types/dwarf/c_gcc_dwarf4_O0.elf");
        for bound in [Some(1), None] {
            let scratch = Scratch::new("debug-cut-lookup");
            let root = scratch.0.join("store");
            let snapshot = crate::store::snapshot_input(&elf, &root, 1 << 24).unwrap();
            let open = || {
                let image = lookup::open_image_in_store(&root, &snapshot.binary_id)?;
                Ok((snapshot.path.clone(), image))
            };
            let session = Session::new(&root, &snapshot.binary_id, &open);
            let writer = Writer {
                by: Source::Agent,
                author: None,
                expected_revision: None,
            };
            TEST_IMPORT_BOUND.with(|cell| cell.set(bound));
            let loaded = load_debug_info(
                &session,
                &Load {
                    path: None,
                    force: false,
                    replace: false,
                    dry_run: false,
                    types_only: false,
                },
                &writer,
            );
            TEST_IMPORT_BOUND.with(|cell| cell.set(None));
            let loaded = loaded.unwrap();
            let look = |kind: Option<&str>, name: &str| {
                tools::list(
                    &root,
                    &snapshot.binary_id,
                    &tools::Listing {
                        name: Some(name.to_owned()),
                        kind: kind.map(str::to_owned),
                        limit: 50,
                        ..Default::default()
                    },
                )
                .unwrap()
            };
            let notes = |answer: &Value| -> Vec<String> {
                answer["partial_imports"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|line| line.as_str().map(str::to_owned))
                    .collect()
            };
            if bound.is_some() {
                assert_eq!(loaded["status"], "partial", "{loaded}");
                let cut_structs = loaded["debug_file"]["not_stored"]["struct"]
                    .as_u64()
                    .unwrap_or(0);
                assert!(cut_structs >= 2, "{loaded}");
                let node = look(Some("struct"), "node");
                assert_eq!(node["status"], "not_found", "{node}");
                let lines = notes(&node);
                assert_eq!(lines.len(), 1, "{node}");
                assert!(
                    lines[0].contains("cut at its size bound")
                        && lines[0].contains(&format!("{cut_structs} struct"))
                        && !lines[0].contains("function_signature"),
                    "{}",
                    lines[0]
                );
                // Per kind: a signature lookup names the signatures.
                let helper = look(Some("signature"), "helper");
                assert_eq!(helper["status"], "not_found", "{helper}");
                let lines = notes(&helper);
                assert!(
                    lines.len() == 1
                        && lines[0].contains("function_signature")
                        && !lines[0].contains(" struct"),
                    "{helper}"
                );
            } else {
                // Counter-case: whole, the type is found, with no note,
                // and a name the file lacks is not said to be cut.
                let node = look(Some("struct"), "node");
                assert_eq!(node["status"], "complete", "{node}");
                assert!(node.get("partial_imports").is_none(), "{node}");
                let none = look(Some("struct"), "no_such_struct");
                assert_eq!(none["status"], "not_found", "{none}");
                assert!(
                    notes(&none).iter().all(|line| !line.contains("size bound")),
                    "{none}"
                );
            }
        }
    }

    #[test]
    fn a_forced_import_is_marked_and_keeps_matched_entries() {
        use crate::types::model::{Abi, DefKind, TypeDef};
        let matched = "a".repeat(16);
        let other = "b".repeat(16);
        let mut set = annotations::AnnotationSet::default();
        set.insert_for_tests(
            store::STRUCT,
            "A",
            annotations::Entry {
                value: json!({"source": "debug_info", "debug_file": matched, "fields": []}),
                by: annotations::Source::Agent,
                author: None,
                time_ms: 0,
                revision: 1,
            },
        );
        let info = DebugInfo {
            types: vec![
                TypeDef::new(DefKind::Struct, "A"),
                TypeDef::new(DefKind::Struct, "B"),
            ],
            ..Default::default()
        };
        let written = |import: &Import| -> Vec<(String, Value)> {
            import
                .edits
                .iter()
                .filter_map(|edit| match edit {
                    Edit::Set { key, value, .. } => {
                        Some((key.clone(), store::unpack(value).into_owned()))
                    }
                    _ => None,
                })
                .collect()
        };
        let forced = convert(&info, &Abi::SYSV_X86_64, &other, &set, false, true, false);
        assert_eq!(forced.skipped_matched, 1);
        let rows = written(&forced);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].0, "B");
        assert_eq!(rows[0].1["forced"], true);
        assert_eq!(rows[0].1["layout"], "forced");
        // With replace, or when matched, the entry is written as before.
        let replaced = convert(&info, &Abi::SYSV_X86_64, &other, &set, true, true, false);
        assert_eq!(written(&replaced).len(), 2);
        let matched_import = convert(&info, &Abi::SYSV_X86_64, &other, &set, false, false, false);
        let rows = written(&matched_import);
        assert_eq!(rows.len(), 2);
        assert!(
            rows.iter()
                .all(|(_, value)| value["forced"].is_null() && value["layout"] == "observed")
        );
    }
}

#[cfg(test)]
mod fold_tests {
    use super::*;
    use crate::types::model::{Abi, Function, Signature, Ty};

    /// What is in `places_O2.dll` from the table of `Shape` on: two slots,
    /// a string literal and a number; the PDB's type has three slots.
    #[test]
    fn a_global_reaches_to_the_next_symbol_and_a_vtable_over_its_functions() {
        use crate::types::model::{DebugInfo, Global, PublicFunction};
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/types/pdb/places_O2.dll");
        let bytes = std::fs::read(path).unwrap();
        let image = object::File::parse(&*bytes).unwrap();
        let global = |name: &str, address| Global {
            name: name.into(),
            linkage_name: None,
            address,
            ty: Ty::Unknown {
                reason: "not read here".into(),
                size: None,
            },
            publics: 0,
            room: None,
        };
        let rooms = |symbols: &[u64], functions: &[u64]| {
            let mut info = DebugInfo {
                symbols: symbols.to_vec(),
                globals: vec![
                    global("Shape::`vftable'", 0x180002018),
                    global("before_i", 0x180003000),
                    global("after_i", 0x180003010),
                ],
                public_functions: (functions.iter())
                    .map(|address| PublicFunction {
                        other_names: Vec::new(),
                        name: "named".into(),
                        linkage_name: "named".into(),
                        address: *address,
                        names: 1,
                        signature: None,
                    })
                    .collect(),
                ..Default::default()
            };
            give_room(&mut info, &image);
            info.globals
                .iter()
                .map(|global| global.room)
                .collect::<Vec<_>>()
        };
        assert_eq!(rooms(&[], &[]), [Some(16), Some(16), None]);
        assert_eq!(
            rooms(&[0x180002028, 0x180003008, 0x180003038], &[]),
            [Some(16), Some(8), Some(0x28)]
        );
        // A name said to be of a function, in the data.
        assert_eq!(
            rooms(&[0x180002020], &[0x180003004]),
            [Some(8), Some(4), None]
        );
    }

    /// One address has one name and one type in the store, and says so where
    /// the debug information gives it more.
    #[test]
    fn a_place_with_several_records_claims_no_more_than_they_agree_on() {
        let base = |name: &str, size| Ty::Base {
            name: name.into(),
            encoding: crate::types::model::Encoding::Signed,
            size,
        };
        let global = |name: &str, address, ty: Ty| crate::types::model::Global {
            name: name.into(),
            linkage_name: None,
            address,
            ty,
            publics: 0,
            room: None,
        };
        let untyped = || Ty::Unknown {
            reason: "public symbol".into(),
            size: None,
        };
        let placed = placed_globals(
            &[
                // One variable: a record with its type, one with its scope.
                global("total", 0x10, base("int", 4)),
                global("ns::total", 0x10, untyped()),
                // Two of one type merged by the linker.
                global("a", 0x20, base("int", 4)),
                global("b", 0x20, base("int", 4)),
                // Two of different types.
                global("c", 0x30, base("int", 4)),
                global("d", 0x30, base("long long", 8)),
                global("alone", 0x40, base("int", 4)),
            ],
            &Abi::WIN64,
            &crate::types::c::NoTypes,
        );
        let shown: Vec<(u64, &str, usize, bool)> = placed
            .iter()
            .map(|global| {
                let typed = !matches!(global.ty, Ty::Unknown { .. });
                (global.address, global.name.as_str(), global.publics, typed)
            })
            .collect();
        assert_eq!(
            shown,
            [
                (0x10, "ns::total", 1, true),
                (0x20, "a", 2, true),
                (0x30, "c", 2, false),
                (0x40, "alone", 0, true),
            ]
        );
    }

    /// A local of an inlined function at a place that is not known may be in
    /// any value. It takes no name from the function's own locals.
    #[test]
    fn an_unknown_place_of_an_inlined_local_leaves_the_others() {
        use crate::types::model::{RegisterKind, RegisterLocal, RegisterRange};
        let local = |name: &str, inlined, memory| RegisterLocal {
            name: name.into(),
            parameter: false,
            inlined,
            memory,
            kind: RegisterKind::Integer,
            size: 8,
            signed: true,
            to: 0,
            ty: None,
            block: None,
            ranges: (!memory)
                .then(|| RegisterRange {
                    register: "rbx",
                    doubtful: false,
                    live: vec![(0x1004, 0x1008)],
                })
                .into_iter()
                .collect(),
        };
        let stored = |inlined: RegisterLocal| {
            let info = DebugInfo {
                format: "pdb",
                functions: vec![Function {
                    name: "f".into(),
                    linkage_name: None,
                    low: 0x1000,
                    high: Some(0x1010),
                    signature: Signature {
                        ret: Some(Ty::Void),
                        ..Default::default()
                    },
                    params: Vec::new(),
                    locals: Vec::new(),
                    external: true,
                    clone: false,
                    untyped: false,
                    params_unpaired: false,
                    param_records: None,
                    publics: Some(0),
                    other_names: Vec::new(),
                    assembly: false,
                    held: Default::default(),
                }],
                register_locals: [(0x1000, Some(vec![local("own", false, false), inlined]))].into(),
                ..Default::default()
            };
            let set = annotations::AnnotationSet::default();
            let of = "c".repeat(16);
            let import = convert(&info, &Abi::WIN64, &of, &set, false, false, false);
            let value = import.edits.iter().find_map(|edit| match edit {
                Edit::Set { kind, value, .. } if kind == store::SIGNATURE => Some(value),
                _ => None,
            });
            store::unpack(value.unwrap()).into_owned()
        };
        let known = stored(local("other", true, false));
        assert_eq!(known["code_bytes"], 0x10);
        assert_eq!(known["registers"].as_array().unwrap().len(), 2);
        let unknown = stored(local("other", true, true));
        assert!(unknown["code_bytes"].is_null(), "{unknown}");
        let rows = unknown["registers"].as_array().unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["name"], "own");
    }

    /// The only prototype at an address is known where a PDB has a type
    /// for every public symbol there; other debug files list no such names.
    #[test]
    fn a_public_symbol_without_a_type_may_be_another_prototype() {
        let function = |publics| Function {
            name: "f".into(),
            linkage_name: None,
            low: 0x1000,
            high: Some(0x1010),
            signature: Signature {
                ret: Some(Ty::Void),
                ..Default::default()
            },
            params: Vec::new(),
            locals: Vec::new(),
            external: true,
            clone: false,
            untyped: false,
            params_unpaired: false,
            param_records: None,
            publics,
            other_names: Vec::new(),
            assembly: false,
            held: Default::default(),
        };
        for (publics, functions, one) in [
            (Some(0), 1, true),
            (Some(1), 1, true),
            (Some(2), 1, false),
            (Some(2), 2, true),
            (None, 1, false),
        ] {
            let info = DebugInfo {
                format: "pdb",
                functions: vec![function(publics); functions],
                ..Default::default()
            };
            let set = annotations::AnnotationSet::default();
            let import = convert(
                &info,
                &Abi::WIN64,
                &"c".repeat(16),
                &set,
                false,
                false,
                false,
            );
            let found = import.edits.iter().any(|edit| match edit {
                Edit::Set { kind, value, .. } if kind == store::SIGNATURE => {
                    store::unpack(value)["one_prototype"] == true
                }
                _ => false,
            });
            assert_eq!(found, one, "{publics:?} {functions}");
        }
    }

    /// A PDB's signatures do not each say that a fold is not seen: the
    /// file's record says it once (store::folds_unseen).
    #[test]
    fn a_pdb_signature_leaves_the_unseen_fold_to_its_file_record() {
        let function = Function {
            name: "f".into(),
            linkage_name: None,
            low: 0x1000,
            high: Some(0x1010),
            signature: Signature {
                ret: Some(Ty::Void),
                ..Default::default()
            },
            params: Vec::new(),
            locals: Vec::new(),
            external: true,
            clone: false,
            untyped: false,
            params_unpaired: false,
            param_records: None,
            publics: None,
            other_names: Vec::new(),
            assembly: false,
            held: Default::default(),
        };
        let info = DebugInfo {
            format: "pdb",
            functions: vec![function],
            ..Default::default()
        };
        let set = annotations::AnnotationSet::default();
        let import = convert(
            &info,
            &Abi::WIN64,
            &"c".repeat(16),
            &set,
            false,
            false,
            false,
        );
        let signatures: Vec<Value> = import
            .edits
            .iter()
            .filter_map(|edit| match edit {
                Edit::Set { kind, value, .. } if kind == store::SIGNATURE => {
                    Some(store::unpack(value).into_owned())
                }
                _ => None,
            })
            .collect();
        assert_eq!(signatures.len(), 1);
        assert!(signatures[0]["folds_unseen"].is_null(), "{}", signatures[0]);
        // Records as many as the parameters: no count is written.
        assert!(
            signatures[0]["param_records"].is_null(),
            "{}",
            signatures[0]
        );
    }

    /// Parameter records fewer than the prototype's parameters, paired by
    /// proof: the entry still says how many records named how many
    /// parameters.
    #[test]
    fn a_signature_says_how_many_parameter_records_it_had_where_they_differ() {
        let int = Ty::Base {
            name: "int".into(),
            size: 4,
            encoding: crate::types::model::Encoding::Signed,
        };
        let function = Function {
            name: "f".into(),
            linkage_name: None,
            low: 0x1000,
            high: Some(0x1010),
            signature: Signature {
                ret: Some(int.clone()),
                params: vec![
                    ("a".into(), int.clone()),
                    (String::new(), int.clone()),
                    ("c".into(), int),
                ],
                ..Default::default()
            },
            params: Vec::new(),
            locals: Vec::new(),
            external: true,
            clone: false,
            untyped: false,
            params_unpaired: false,
            param_records: Some(2),
            publics: None,
            other_names: Vec::new(),
            assembly: false,
            held: Default::default(),
        };
        let info = DebugInfo {
            format: "pdb",
            functions: vec![function],
            ..Default::default()
        };
        let set = annotations::AnnotationSet::default();
        let import = convert(
            &info,
            &Abi::WIN64,
            &"c".repeat(16),
            &set,
            false,
            false,
            false,
        );
        let value = import
            .edits
            .iter()
            .find_map(|edit| match edit {
                Edit::Set { kind, value, .. } if kind == store::SIGNATURE => {
                    Some(store::unpack(value).into_owned())
                }
                _ => None,
            })
            .unwrap();
        assert_eq!(
            value["param_records"],
            json!({"records": 2, "parameters": 3}),
            "{value}"
        );
        assert!(value["params_unpaired"].is_null(), "{value}");
    }
}

#[cfg(all(test, unix))]
mod pinned_tests {
    use super::*;
    use std::os::unix::fs::symlink;

    #[test]
    fn debug_digest_keeps_admitted_bytes_after_path_swap() -> Result<()> {
        use crate::strings::fixtures::Scratch;

        let scratch = Scratch::new("pinned-debug-file-swap");
        let imports = scratch.0.join("imports");
        fs::create_dir(&imports)?;
        let source = imports.join("t64.pdb");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/types/pdb/t64.pdb"),
            &source,
        )?;
        let expected = digest_file(&source)?;
        let outside = scratch.0.join("outside.pdb");
        fs::write(&outside, b"replacement debug file")?;
        let root = imports.canonicalize()?;
        let canonical = source.canonicalize()?;
        let pinned = crate::store::pin_input_under_root(
            &canonical,
            &root,
            &scratch.0.join("store"),
            MAX_DEBUG_FILE_BYTES,
        )?;
        fs::rename(&source, imports.join("saved.pdb"))?;
        symlink(&outside, &source)?;
        let observed = digest_file(pinned.path())?;
        assert_eq!(observed, expected);
        Ok(())
    }
}
