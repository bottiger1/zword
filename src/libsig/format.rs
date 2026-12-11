//! The signature set file: format `zword-libsig`, version 1.
//!
//! A set is UTF-8 text, one record per line, fields separated by a tab.
//! Every free-text field is escaped (see [`escape`]) so that it holds no
//! tab, newline, or separator. `docs/library-signatures.md` describes the
//! format for people; this module is its only reader and writer.
//!
//! ```text
//! zword-libsig	1
//! set	name=libc	version=2.39	arch=x86_64	object_format=elf	source=/usr/lib/x86_64-linux-gnu/libc.a	source_sha256=<64 hex>	generator=zword 0.1.0	functions=2899
//! compiler	GCC:%20(Ubuntu%2013.3.0)%2013.3.0
//! skipped	too_large	1
//! f	<name>	<len>	<hash>	<prefix>	<masks>	<aliases>	<refs>	<member>
//! ```
//!
//! A function record holds:
//! - `name`: the symbol; `aliases`: other symbols naming the same code
//!   (`-` when none), comma separated;
//! - `len`: the length in bytes of the function's code, decimal;
//! - `hash`: FNV-1a 64 of the masked body, 16 hex digits;
//! - `prefix`: the first [`PREFIX_BYTES`] bytes (fewer when the function is
//!   shorter) with the mask applied, hex;
//! - `masks`: `-`, or comma separated `offset:mask` items: at the decimal
//!   byte offset, the hex mask bytes. A mask bit 1 keeps the bit; 0 marks a
//!   bit the linker may change (a relocated field). Bytes outside every item
//!   are kept whole;
//! - `refs`: `-`, or `;` separated `offset:kind:adjust:target` items: at the
//!   relocated field `offset`, a `call` to the function named `target`, the
//!   address of the `data` symbol (or function) named `target`, or a
//!   `str`ing whose first bytes are `target`. The referenced address is the
//!   field's address plus the field's value plus `adjust` (decimal, signed);
//!   on AArch64 the field value of a branch is its displacement in bytes;
//! - `member`: the archive member (object file) the function came from;
//! - `fields` (optional; sets written before it existed lack it): what
//!   every relocated field of the code addresses, so that a match can be
//!   checked field by field. `!` when some field could not be described
//!   (the match is then never exact), `-` when the code has none, or `;`
//!   separated `offset:adjust:content:target` items. The offset has a
//!   prefix for a field that is not a 32-bit PC-relative displacement: `s`
//!   a sign-extended 32-bit address, `u` a 32-bit address, `q` a 64-bit
//!   address, `g` a PC-relative displacement of a GOT slot the linker may
//!   have relaxed into one of the place itself. The addressed place is the
//!   field's address (not for an address) plus the field's value plus
//!   `adjust`: the
//!   start of the symbol named `target` (`-` for an unnamed place), whose
//!   first bytes are `content`: `-` (not recorded), `r<hex>` (read-only),
//!   `w<hex>` (initialised writable data), each byte two hex digits or
//!   `..` for a byte a relocation of the data sets, or `z<count>` (that
//!   many zero-initialised bytes).
//!
//! A data record, `d<TAB>name<TAB>content`, gives the first bytes of data
//! the library defines under an external name (content as in a field): a
//! field of any set that names it without content is checked by them.

use std::{collections::BTreeMap, fmt::Write as _};

use anyhow::{Context, Result, bail, ensure};

/// The first line of every set file.
pub const MAGIC: &str = "zword-libsig";
pub const VERSION: u32 = 1;
/// Bytes of a function's start kept verbatim (masked) as its lookup key.
pub const PREFIX_BYTES: usize = 32;
/// Longest function a signature describes.
pub const MAX_FUNCTION_BYTES: u32 = 1 << 20;
/// Signatures one set holds at most.
pub const MAX_SIGNATURES: usize = 1_000_000;
/// Bytes of a set file read at most.
pub const MAX_SET_BYTES: u64 = 256 << 20;
/// References one signature keeps.
pub const MAX_REFS: usize = 8;
/// Aliases one signature keeps.
pub const MAX_ALIASES: usize = 16;
/// Bytes of a referenced string kept.
pub const MAX_STRING_REF: usize = 64;
/// Bytes of a name (after unescaping).
pub const MAX_NAME_BYTES: usize = 4096;
/// Mask items of one signature.
pub const MAX_MASKS: usize = 1 << 16;
/// Fields one signature describes at most; a function with more has none
/// recorded (`!`).
pub const MAX_FIELDS: usize = 4096;
/// Bytes of an addressed place's content recorded.
pub const MAX_CONTENT: usize = 64;
/// Data records one set holds.
pub const MAX_DATA: usize = 1 << 20;
/// Header values (compiler strings, skip reasons) kept.
pub const MAX_HEADER_ITEMS: usize = 256;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Arch {
    X86_64,
    Aarch64,
}

impl Arch {
    pub fn as_str(self) -> &'static str {
        match self {
            Arch::X86_64 => "x86_64",
            Arch::Aarch64 => "aarch64",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "x86_64" => Some(Arch::X86_64),
            "aarch64" => Some(Arch::Aarch64),
            _ => None,
        }
    }
}

/// One masked range: `bits[i]` keeps the bits of byte `offset + i` it has set.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Mask {
    pub offset: u32,
    pub bits: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RefKind {
    Call,
    Str,
    Data,
}

impl RefKind {
    pub fn as_str(self) -> &'static str {
        match self {
            RefKind::Call => "call",
            RefKind::Str => "str",
            RefKind::Data => "data",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    /// Offset of the relocated field (AArch64: of the instruction).
    pub offset: u32,
    pub kind: RefKind,
    pub adjust: i64,
    /// A function name, or the first bytes of a string (at most
    /// [`MAX_STRING_REF`]).
    pub target: Vec<u8>,
}

/// What one relocated field addresses: the place's symbol, its first
/// bytes, or both.
/// How a relocated field gives its place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldForm {
    /// A 32-bit displacement from the field's address.
    Pc32,
    /// A sign-extended 32-bit address.
    Abs32Signed,
    /// A 32-bit address.
    Abs32,
    /// A 64-bit address.
    Abs64,
    /// A 32-bit displacement of a GOT slot holding the place's address, or
    /// of the place itself where the linker relaxed the instruction.
    Got,
    /// A 32-bit address relative to the image base (COFF `ADDR32NB`).
    Rva32,
    /// A 32-bit offset of a thread-local variable from the thread pointer,
    /// past the end of the TLS block (ELF `TPOFF32`, local exec).
    TpOff32,
    /// A 32-bit offset from the start of the TLS section (COFF `SECREL`).
    SecRel32,
}

impl FieldForm {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            FieldForm::Pc32 => "",
            FieldForm::Abs32Signed => "s",
            FieldForm::Abs32 => "u",
            FieldForm::Abs64 => "q",
            FieldForm::Got => "g",
            FieldForm::Rva32 => "n",
            FieldForm::TpOff32 => "t",
            FieldForm::SecRel32 => "e",
        }
    }

    /// Bytes of the field.
    pub fn width(self) -> usize {
        if self == FieldForm::Abs64 { 8 } else { 4 }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Field {
    pub form: FieldForm,
    pub offset: u32,
    pub adjust: i64,
    pub content: Option<Content>,
    pub target: Option<String>,
}

/// The first bytes of an addressed place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Content {
    /// Bytes of read-only (`writable: false`) or initialised writable data
    /// or code; `None` for a byte a relocation of the data sets. `size` is
    /// the place's whole size, more than the bytes when they were cut at
    /// [`MAX_CONTENT`]; `None` when a set written before sizes were
    /// recorded cut it there. `pointers` say what the relocated bytes
    /// address, where a named symbol does.
    Bytes {
        writable: bool,
        bytes: Vec<Option<u8>>,
        size: Option<u32>,
        pointers: Vec<Pointer>,
    },
    /// Zero-initialised bytes: the place's whole size.
    Zero(u32),
}

/// An address stored in data: at `offset` of the content, in `form` (an
/// absolute or image-relative address), the symbol `target` less `adjust`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pointer {
    /// From the content's start; `-8` for the address-sized slot just
    /// before the place (an MSVC vtable's complete object locator).
    pub offset: i32,
    pub form: FieldForm,
    pub adjust: i64,
    pub target: String,
    /// `target` is a local symbol (a static function) of the object that
    /// defines the data: written `l` before the form.
    pub local: bool,
}

/// Pointers one content records at most.
pub const MAX_POINTERS: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signature {
    pub name: String,
    pub aliases: Vec<String>,
    pub len: u32,
    pub hash: u64,
    pub prefix: Vec<u8>,
    pub masks: Vec<Mask>,
    pub refs: Vec<Reference>,
    pub member: String,
    /// Every relocated field, when the set records them and each could be
    /// described (`None`: not recorded, or some field could not be).
    pub fields: Option<Vec<Field>>,
}

impl Signature {
    /// The keep-mask of the first `count` bytes.
    pub fn prefix_mask(&self, count: usize) -> Vec<u8> {
        let mut mask = vec![0xff; count];
        for item in &self.masks {
            let start = item.offset as usize;
            if start >= count {
                continue;
            }
            for (index, bits) in item.bits.iter().enumerate() {
                if let Some(slot) = mask.get_mut(start + index) {
                    *slot &= bits;
                }
            }
        }
        mask
    }

    /// Bits the masks keep, in bytes (rounded down).
    pub fn solid_bytes(&self) -> u32 {
        let masked: u32 = self
            .masks
            .iter()
            .flat_map(|item| item.bits.iter())
            .map(|bits| bits.count_zeros())
            .sum();
        (self.len.saturating_mul(8).saturating_sub(masked)) / 8
    }
}

/// FNV-1a 64 of `bytes` masked by `masks` (offsets relative to `bytes`).
pub fn masked_hash(bytes: &[u8], masks: &[Mask]) -> u64 {
    fnv64(&apply_masks(bytes, masks))
}

/// FNV-1a 64.
pub fn fnv64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Sort masks by offset and merge overlapping or adjacent items.
pub fn normalize_masks(masks: &mut Vec<Mask>, len: u32) {
    let mut bytes: BTreeMap<u32, u8> = BTreeMap::new();
    for item in masks.iter() {
        for (index, bits) in item.bits.iter().enumerate() {
            let Some(at) = item.offset.checked_add(index as u32) else {
                continue;
            };
            if at >= len {
                continue;
            }
            *bytes.entry(at).or_insert(0xff) &= bits;
        }
    }
    let mut out: Vec<Mask> = Vec::new();
    for (at, bits) in bytes {
        if bits == 0xff {
            continue;
        }
        match out.last_mut() {
            Some(last) if last.offset + last.bits.len() as u32 == at => last.bits.push(bits),
            _ => out.push(Mask {
                offset: at,
                bits: vec![bits],
            }),
        }
    }
    *masks = out;
}

/// Apply masks to a copy of `bytes`.
pub fn apply_masks(bytes: &[u8], masks: &[Mask]) -> Vec<u8> {
    let mut out = bytes.to_vec();
    for item in masks {
        for (index, bits) in item.bits.iter().enumerate() {
            if let Some(slot) = out.get_mut(item.offset as usize + index) {
                *slot &= bits;
            }
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetHeader {
    pub name: String,
    pub version: String,
    pub arch: Option<Arch>,
    /// `elf` or `coff`: the object format the set was built from.
    pub object_format: String,
    pub source: String,
    pub source_sha256: String,
    pub generator: String,
    pub compilers: Vec<String>,
    /// Functions not described, by reason.
    pub skipped: BTreeMap<String, u64>,
}

#[derive(Debug, Clone, Default)]
pub struct SigSet {
    pub header: SetHeader,
    pub signatures: Vec<Signature>,
    /// The first bytes of the data the library defines for other code
    /// (external symbols outside code), by name: `d` records. A field
    /// naming one, in this set or another, is checked by them.
    pub data: Vec<(String, Content)>,
}

/// Escape bytes that are not printable ASCII or are separators: `%XX`.
pub fn escape(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    for &byte in bytes {
        if (0x21..=0x7e).contains(&byte) && !b"%,;:=\t".contains(&byte) {
            out.push(byte as char);
        } else {
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

pub fn unescape(text: &str, max: usize) -> Result<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len().min(max));
    let mut index = 0;
    while index < bytes.len() {
        ensure!(out.len() < max, "a field exceeds {max} bytes");
        if bytes[index] == b'%' {
            let digits = text
                .get(index + 1..index + 3)
                .context("a truncated escape")?;
            out.push(u8::from_str_radix(digits, 16).context("a malformed escape")?);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    Ok(out)
}

fn unescape_name(text: &str) -> Result<String> {
    let bytes = unescape(text, MAX_NAME_BYTES)?;
    ensure!(!bytes.is_empty(), "an empty name");
    String::from_utf8(bytes).context("a name that is not UTF-8")
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

fn unhex(text: &str, max: usize) -> Result<Vec<u8>> {
    ensure!(
        text.len() % 2 == 0 && text.len() / 2 <= max,
        "malformed hex"
    );
    (0..text.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&text[at..at + 2], 16).context("malformed hex"))
        .collect()
}

/// Write a set as text.
pub fn write(set: &SigSet) -> String {
    let header = &set.header;
    let mut out = String::new();
    let _ = writeln!(out, "{MAGIC}\t{VERSION}");
    let _ = writeln!(
        out,
        "set\tname={}\tversion={}\tarch={}\tobject_format={}\tsource={}\tsource_sha256={}\tgenerator={}\tfunctions={}",
        escape(header.name.as_bytes()),
        escape(header.version.as_bytes()),
        header.arch.map_or("unknown", Arch::as_str),
        escape(header.object_format.as_bytes()),
        escape(header.source.as_bytes()),
        escape(header.source_sha256.as_bytes()),
        escape(header.generator.as_bytes()),
        set.signatures.len()
    );
    for compiler in header.compilers.iter().take(MAX_HEADER_ITEMS) {
        let _ = writeln!(out, "compiler\t{}", escape(compiler.as_bytes()));
    }
    for (reason, count) in header.skipped.iter().take(MAX_HEADER_ITEMS) {
        let _ = writeln!(out, "skipped\t{}\t{count}", escape(reason.as_bytes()));
    }
    for (name, content) in set.data.iter().take(MAX_DATA) {
        let _ = writeln!(
            out,
            "d\t{}\t{}",
            escape(name.as_bytes()),
            content_text(content)
        );
    }
    for signature in &set.signatures {
        let masks = if signature.masks.is_empty() {
            "-".to_owned()
        } else {
            signature
                .masks
                .iter()
                .map(|item| format!("{}:{}", item.offset, hex(&item.bits)))
                .collect::<Vec<_>>()
                .join(",")
        };
        let aliases = if signature.aliases.is_empty() {
            "-".to_owned()
        } else {
            signature
                .aliases
                .iter()
                .map(|alias| escape(alias.as_bytes()))
                .collect::<Vec<_>>()
                .join(",")
        };
        let refs = if signature.refs.is_empty() {
            "-".to_owned()
        } else {
            signature
                .refs
                .iter()
                .map(|item| {
                    format!(
                        "{}:{}:{}:{}",
                        item.offset,
                        item.kind.as_str(),
                        item.adjust,
                        escape(&item.target)
                    )
                })
                .collect::<Vec<_>>()
                .join(";")
        };
        let fields = match &signature.fields {
            None => "!".to_owned(),
            Some(fields) if fields.is_empty() => "-".to_owned(),
            Some(fields) => fields
                .iter()
                .map(|field| {
                    let content = field
                        .content
                        .as_ref()
                        .map_or_else(|| "-".to_owned(), content_text);
                    format!(
                        "{}{}:{}:{content}:{}",
                        field.form.prefix(),
                        field.offset,
                        field.adjust,
                        field
                            .target
                            .as_deref()
                            .map_or_else(|| "-".to_owned(), |name| escape(name.as_bytes()))
                    )
                })
                .collect::<Vec<_>>()
                .join(";"),
        };
        let _ = writeln!(
            out,
            "f\t{}\t{}\t{:016x}\t{}\t{masks}\t{aliases}\t{refs}\t{}\t{fields}",
            escape(signature.name.as_bytes()),
            signature.len,
            signature.hash,
            hex(&signature.prefix),
            escape(signature.member.as_bytes()),
        );
    }
    out
}

/// A content as the set file spells it: `r<hex>`, `w<hex>` (`..` for a
/// relocated byte), each followed by `,<form><offset>=<adjust>=<target>`
/// for each pointer, or `z<count>`; content that reaches [`MAX_CONTENT`]
/// bytes has `+<size>`, the place's whole size, after its bytes.
fn content_text(content: &Content) -> String {
    match content {
        Content::Zero(count) if *count as usize >= MAX_CONTENT => format!("z{MAX_CONTENT}+{count}"),
        Content::Zero(count) => format!("z{count}"),
        Content::Bytes {
            writable,
            bytes,
            size,
            pointers,
        } => {
            let mut text = String::from(if *writable { "w" } else { "r" });
            for byte in bytes {
                match byte {
                    Some(byte) => {
                        let _ = write!(text, "{byte:02x}");
                    }
                    None => text.push_str(".."),
                }
            }
            if bytes.len() >= MAX_CONTENT
                && let Some(size) = size
            {
                let _ = write!(text, "+{size}");
            }
            for pointer in pointers {
                let _ = write!(
                    text,
                    ",{}{}{}={}={}",
                    if pointer.local { "l" } else { "" },
                    pointer.form.prefix(),
                    pointer.offset,
                    pointer.adjust,
                    escape(pointer.target.as_bytes())
                );
            }
            text
        }
    }
}

/// [`content_text`] read back; `-` is no content.
fn parse_content(text: &str) -> Result<Option<Content>> {
    Ok(match text.split_at_checked(1) {
        Some(("-", "")) => None,
        Some(("z", count)) => {
            let (count, size) = split_size(count)?;
            let count: u32 = count.parse().context("zero count")?;
            ensure!(
                (1..=MAX_CONTENT as u32).contains(&count),
                "a zero count out of range"
            );
            match size {
                Some(size) => {
                    ensure!(count as usize == MAX_CONTENT, "a size after uncut content");
                    Some(Content::Zero(size))
                }
                // Zeros the size of the cut, and the rest unknown.
                None if count as usize == MAX_CONTENT => Some(Content::Bytes {
                    writable: true,
                    bytes: vec![Some(0); MAX_CONTENT],
                    size: None,
                    pointers: Vec::new(),
                }),
                None => Some(Content::Zero(count)),
            }
        }
        Some((class @ ("r" | "w"), rest)) => {
            let mut items = rest.split(',');
            let (digits, size) = split_size(items.next().unwrap_or_default())?;
            ensure!(
                !digits.is_empty() && digits.len() % 2 == 0 && digits.len() / 2 <= MAX_CONTENT,
                "malformed content"
            );
            let bytes = (0..digits.len())
                .step_by(2)
                .map(|at| match &digits[at..at + 2] {
                    ".." => Ok(None),
                    pair => u8::from_str_radix(pair, 16)
                        .map(Some)
                        .context("malformed content"),
                })
                .collect::<Result<Vec<_>>>()?;
            let mut pointers = Vec::new();
            for item in items {
                ensure!(pointers.len() < MAX_POINTERS, "too many pointers");
                let (local, item) = match item.strip_prefix('l') {
                    Some(rest) => (true, rest),
                    None => (false, item),
                };
                let mut parts = item.splitn(3, '=');
                let (form, offset) = split_form_text(parts.next().context("pointer offset")?);
                let offset: i32 = offset.parse().context("pointer offset")?;
                ensure!(
                    matches!(
                        form,
                        FieldForm::Abs64 | FieldForm::Abs32 | FieldForm::Rva32 | FieldForm::Pc32
                    ),
                    "a pointer form data does not hold"
                );
                match usize::try_from(offset) {
                    Ok(start) => {
                        let end = start + form.width();
                        ensure!(
                            end <= bytes.len() && bytes[start..end].iter().all(Option::is_none),
                            "a pointer outside the relocated bytes"
                        );
                    }
                    Err(_) => ensure!(
                        offset == -8 && form == FieldForm::Abs64,
                        "a pointer before the place other than its address-sized slot"
                    ),
                }
                let adjust: i64 = parts
                    .next()
                    .context("pointer adjust")?
                    .parse()
                    .context("pointer adjust")?;
                let target = unescape_name(parts.next().context("pointer target")?)?;
                pointers.push(Pointer {
                    offset,
                    form,
                    adjust,
                    target,
                    local,
                });
            }
            let cut = bytes.len() == MAX_CONTENT;
            ensure!(cut || size.is_none(), "a size after uncut content");
            let size = if cut { size } else { Some(bytes.len() as u32) };
            Some(Content::Bytes {
                writable: class == "w",
                bytes,
                size,
                pointers,
            })
        }
        _ => bail!("an unknown content"),
    })
}

/// Content's recorded part and the whole size after `+`, which content cut
/// at [`MAX_CONTENT`] bytes has; a set written before sizes were recorded
/// has none.
fn split_size(text: &str) -> Result<(&str, Option<u32>)> {
    Ok(match text.split_once('+') {
        Some((text, size)) => {
            let size: u32 = size.parse().context("content size")?;
            ensure!(size as usize >= MAX_CONTENT, "a content size out of range");
            (text, Some(size))
        }
        None => (text, None),
    })
}

/// Parse a set. Every field is checked: a damaged or foreign file is an
/// error, never a partial set.
pub fn parse(text: &str) -> Result<SigSet> {
    ensure!(
        text.len() as u64 <= MAX_SET_BYTES,
        "a signature set holds at most {MAX_SET_BYTES} bytes"
    );
    let mut lines = text.lines().enumerate();
    let (_, first) = lines.next().context("an empty signature set")?;
    let mut magic = first.split('\t');
    ensure!(
        magic.next() == Some(MAGIC),
        "not a zword signature set (no {MAGIC} line)"
    );
    let version: u32 = magic
        .next()
        .context("no format version")?
        .parse()
        .context("a malformed format version")?;
    ensure!(
        version == VERSION,
        "signature set format version {version} is not supported (this build reads {VERSION})"
    );
    let mut set = SigSet::default();
    let mut declared = None;
    let mut seen_header = false;
    for (number, line) in lines {
        let line_number = number + 1;
        if line.is_empty() {
            continue;
        }
        let result = (|| -> Result<()> {
            let mut fields = line.split('\t');
            match fields.next() {
                Some("set") => {
                    ensure!(!seen_header, "a second set line");
                    seen_header = true;
                    for field in fields {
                        let (key, value) = field.split_once('=').context("a malformed field")?;
                        let text = || -> Result<String> {
                            String::from_utf8(unescape(value, MAX_NAME_BYTES)?).context("not UTF-8")
                        };
                        match key {
                            "name" => set.header.name = text()?,
                            "version" => set.header.version = text()?,
                            "arch" => set.header.arch = Arch::parse(value),
                            "object_format" => set.header.object_format = text()?,
                            "source" => set.header.source = text()?,
                            "source_sha256" => set.header.source_sha256 = text()?,
                            "generator" => set.header.generator = text()?,
                            "functions" => {
                                let count: usize = value.parse().context("functions")?;
                                ensure!(count <= MAX_SIGNATURES, "too many functions");
                                declared = Some(count);
                            }
                            // Later versions of version 1 writers may add keys.
                            _ => {}
                        }
                    }
                }
                Some("compiler") => {
                    if set.header.compilers.len() < MAX_HEADER_ITEMS {
                        let value = fields.next().context("no compiler")?;
                        set.header.compilers.push(
                            String::from_utf8_lossy(&unescape(value, MAX_NAME_BYTES)?).into_owned(),
                        );
                    }
                }
                Some("skipped") => {
                    if set.header.skipped.len() < MAX_HEADER_ITEMS {
                        let reason = String::from_utf8_lossy(&unescape(
                            fields.next().context("no reason")?,
                            MAX_NAME_BYTES,
                        )?)
                        .into_owned();
                        let count: u64 = fields
                            .next()
                            .context("no count")?
                            .parse()
                            .context("count")?;
                        set.header.skipped.insert(reason, count);
                    }
                }
                Some("f") => {
                    ensure!(seen_header, "a function before the set line");
                    ensure!(
                        set.signatures.len() < MAX_SIGNATURES,
                        "more than {MAX_SIGNATURES} functions"
                    );
                    set.signatures.push(parse_function(fields)?);
                }
                Some("d") => {
                    ensure!(seen_header, "data before the set line");
                    ensure!(
                        set.data.len() < MAX_DATA,
                        "more than {MAX_DATA} data records"
                    );
                    let name = unescape_name(fields.next().context("no data name")?)?;
                    let content = parse_content(fields.next().context("no data content")?)?
                        .context("data without content")?;
                    ensure!(fields.next().is_none(), "a data record with extra fields");
                    set.data.push((name, content));
                }
                Some(other) => bail!("unknown record {other:?}"),
                None => {}
            }
            Ok(())
        })();
        result.with_context(|| format!("signature set line {line_number}"))?;
    }
    ensure!(seen_header, "no set line");
    ensure!(
        set.header.arch.is_some(),
        "the set names no known architecture"
    );
    if let Some(count) = declared {
        ensure!(
            count == set.signatures.len(),
            "the set declares {count} functions and holds {}",
            set.signatures.len()
        );
    }
    Ok(set)
}

fn parse_function<'a>(mut fields: impl Iterator<Item = &'a str>) -> Result<Signature> {
    let mut next = |what: &str| fields.next().with_context(|| format!("no {what}"));
    let name = unescape_name(next("name")?)?;
    let len: u32 = next("length")?.parse().context("length")?;
    ensure!(
        (1..=MAX_FUNCTION_BYTES).contains(&len),
        "length {len} out of range"
    );
    let hash = u64::from_str_radix(next("hash")?, 16).context("hash")?;
    let prefix = unhex(next("prefix")?, PREFIX_BYTES)?;
    ensure!(
        prefix.len() == (len as usize).min(PREFIX_BYTES),
        "the prefix length does not match the function length"
    );
    let masks_text = next("masks")?;
    let mut masks = Vec::new();
    if masks_text != "-" {
        for item in masks_text.split(',') {
            ensure!(masks.len() < MAX_MASKS, "too many masks");
            let (offset, bits) = item.split_once(':').context("a malformed mask")?;
            let offset: u32 = offset.parse().context("mask offset")?;
            let bits = unhex(bits, MAX_FUNCTION_BYTES as usize)?;
            ensure!(
                !bits.is_empty() && u64::from(offset) + bits.len() as u64 <= u64::from(len),
                "a mask outside the function"
            );
            masks.push(Mask { offset, bits });
        }
        ensure!(
            masks
                .windows(2)
                .all(|pair| pair[0].offset + pair[0].bits.len() as u32 <= pair[1].offset),
            "masks out of order or overlapping"
        );
    }
    let aliases_text = next("aliases")?;
    let mut aliases = Vec::new();
    if aliases_text != "-" {
        for alias in aliases_text.split(',') {
            ensure!(aliases.len() < MAX_ALIASES, "too many aliases");
            aliases.push(unescape_name(alias)?);
        }
    }
    let refs_text = next("references")?;
    let mut refs = Vec::new();
    if refs_text != "-" {
        for item in refs_text.split(';') {
            ensure!(refs.len() < MAX_REFS, "too many references");
            let mut parts = item.splitn(4, ':');
            let offset: u32 = parts
                .next()
                .context("reference offset")?
                .parse()
                .context("reference offset")?;
            ensure!(offset < len, "a reference outside the function");
            let kind = match parts.next() {
                Some("call") => RefKind::Call,
                Some("str") => RefKind::Str,
                Some("data") => RefKind::Data,
                _ => bail!("an unknown reference kind"),
            };
            let adjust: i64 = parts
                .next()
                .context("reference adjust")?
                .parse()
                .context("reference adjust")?;
            let target = unescape(
                parts.next().context("reference target")?,
                MAX_NAME_BYTES.max(MAX_STRING_REF),
            )?;
            ensure!(!target.is_empty(), "an empty reference target");
            refs.push(Reference {
                offset,
                kind,
                adjust,
                target,
            });
        }
    }
    let member = String::from_utf8_lossy(&unescape(next("member")?, MAX_NAME_BYTES)?).into_owned();
    let recorded = match fields.next() {
        None | Some("!") => None,
        Some("-") => Some(Vec::new()),
        Some(text) => Some(parse_fields(text, len)?),
    };
    ensure!(
        fields.next().is_none(),
        "a function record with extra fields"
    );
    let signature = Signature {
        name,
        aliases,
        len,
        hash,
        prefix,
        masks,
        refs,
        member,
        fields: recorded,
    };
    let mask = signature.prefix_mask(signature.prefix.len());
    ensure!(
        signature
            .prefix
            .iter()
            .zip(&mask)
            .all(|(byte, bits)| byte & !bits == 0),
        "the prefix has bits its mask clears"
    );
    Ok(signature)
}

/// `[form]offset` of a field or pointer.
fn split_form(text: &str) -> Result<(FieldForm, u32)> {
    let (form, digits) = split_form_text(text);
    Ok((form, digits.parse().context("offset")?))
}

/// The form prefix of `[form]offset` and the offset's text.
fn split_form_text(text: &str) -> (FieldForm, &str) {
    match text.split_at_checked(1) {
        Some(("s", rest)) => (FieldForm::Abs32Signed, rest),
        Some(("u", rest)) => (FieldForm::Abs32, rest),
        Some(("q", rest)) => (FieldForm::Abs64, rest),
        Some(("g", rest)) => (FieldForm::Got, rest),
        Some(("n", rest)) => (FieldForm::Rva32, rest),
        Some(("t", rest)) => (FieldForm::TpOff32, rest),
        Some(("e", rest)) => (FieldForm::SecRel32, rest),
        _ => (FieldForm::Pc32, text),
    }
}

fn parse_fields(text: &str, len: u32) -> Result<Vec<Field>> {
    let mut fields = Vec::new();
    for item in text.split(';') {
        ensure!(fields.len() < MAX_FIELDS, "too many fields");
        let mut parts = item.splitn(4, ':');
        let (form, offset) = split_form(parts.next().context("field offset")?)?;
        ensure!(
            u64::from(offset) + form.width() as u64 <= u64::from(len),
            "a field outside the function"
        );
        let adjust: i64 = parts
            .next()
            .context("field adjust")?
            .parse()
            .context("field adjust")?;
        let content = parse_content(parts.next().context("field content")?)?;
        let target = match parts.next().context("field target")? {
            "-" => None,
            name => Some(unescape_name(name)?),
        };
        ensure!(
            content.is_some() || target.is_some(),
            "a field with neither content nor target"
        );
        fields.push(Field {
            form,
            offset,
            adjust,
            content,
            target,
        });
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> SigSet {
        let body = [0x55u8, 0x48, 0x89, 0xe5, 0xe8, 1, 2, 3, 4, 0x5d, 0xc3];
        let masks = vec![Mask {
            offset: 5,
            bits: vec![0; 4],
        }];
        SigSet {
            header: SetHeader {
                name: "libdemo".into(),
                version: "1.0 beta".into(),
                arch: Some(Arch::X86_64),
                object_format: "elf".into(),
                source: "/tmp/lib demo.a".into(),
                source_sha256: "ab".repeat(32),
                generator: "zword test".into(),
                compilers: vec!["GCC: (Ubuntu) 13.3.0".into()],
                skipped: BTreeMap::from([("too_short".into(), 3)]),
            },
            signatures: vec![Signature {
                name: "demo:fn%1".into(),
                aliases: vec!["__demo".into()],
                len: body.len() as u32,
                hash: masked_hash(&body, &masks),
                prefix: apply_masks(&body, &masks),
                masks,
                refs: vec![Reference {
                    offset: 5,
                    kind: RefKind::Str,
                    adjust: 4,
                    target: b"hello;\tworld".to_vec(),
                }],
                member: "demo.o".into(),
                fields: Some(vec![
                    Field {
                        form: FieldForm::Pc32,
                        offset: 5,
                        adjust: 4,
                        content: Some(Content::Bytes {
                            writable: false,
                            bytes: vec![Some(b'h'), None, Some(0)],
                            size: Some(3),
                            pointers: Vec::new(),
                        }),
                        target: None,
                    },
                    Field {
                        form: FieldForm::Got,
                        offset: 5,
                        adjust: -4,
                        content: Some(Content::Zero(8)),
                        target: Some("a:b;c".into()),
                    },
                ]),
            }],
            data: vec![
                ("flag".into(), Content::Zero(8)),
                (
                    "table".into(),
                    Content::Bytes {
                        writable: true,
                        bytes: [vec![None; 8], vec![Some(7)]].concat(),
                        size: Some(9),
                        pointers: vec![
                            Pointer {
                                offset: -8,
                                form: FieldForm::Abs64,
                                adjust: 0,
                                target: "??_R4x@@6B@".into(),
                                local: false,
                            },
                            Pointer {
                                offset: 0,
                                form: FieldForm::Abs64,
                                adjust: -16,
                                target: "vt:x".into(),
                                local: false,
                            },
                        ],
                    },
                ),
                ("big".into(), Content::Zero(4096)),
                (
                    "long".into(),
                    Content::Bytes {
                        writable: false,
                        bytes: [vec![None; 8], vec![Some(1); MAX_CONTENT - 8]].concat(),
                        size: Some(200),
                        pointers: vec![Pointer {
                            offset: 0,
                            form: FieldForm::Abs64,
                            adjust: 0,
                            target: "a+b".into(),
                            local: true,
                        }],
                    },
                ),
            ],
        }
    }

    #[test]
    fn content_cut_at_its_limit_states_the_whole_size() {
        let full = "01".repeat(MAX_CONTENT);
        assert!(
            content_text(&parse_content(&format!("r{full}+200")).unwrap().unwrap())
                == format!("r{full}+200")
        );
        assert_eq!(
            parse_content(&format!("z{MAX_CONTENT}+4096")).unwrap(),
            Some(Content::Zero(4096))
        );
        assert_eq!(
            content_text(&Content::Zero(MAX_CONTENT as u32)),
            format!("z{MAX_CONTENT}+{MAX_CONTENT}")
        );
        // A set written before sizes were recorded: content of the limit's
        // length may have been cut, so its size is not known.
        assert_eq!(
            parse_content(&format!("r{full}")).unwrap(),
            Some(Content::Bytes {
                writable: false,
                bytes: vec![Some(1); MAX_CONTENT],
                size: None,
                pointers: Vec::new(),
            })
        );
        assert_eq!(
            parse_content(&format!("z{MAX_CONTENT}")).unwrap(),
            Some(Content::Bytes {
                writable: true,
                bytes: vec![Some(0); MAX_CONTENT],
                size: None,
                pointers: Vec::new(),
            })
        );
        // Shorter content is the whole place.
        assert_eq!(
            parse_content("r0102").unwrap(),
            Some(Content::Bytes {
                writable: false,
                bytes: vec![Some(1), Some(2)],
                size: Some(2),
                pointers: Vec::new(),
            })
        );
        for damaged in [
            "r0102+64",
            "z8+64",
            &format!("r{full}+63"),
            &format!("r{full}+x"),
            "z64+",
        ] {
            assert!(parse_content(damaged).is_err(), "{damaged}");
        }
    }

    #[test]
    fn a_set_survives_writing_and_reading() {
        let set = sample();
        let text = write(&set);
        let read = parse(&text).unwrap();
        assert_eq!(read.header, set.header);
        assert_eq!(read.signatures, set.signatures);
        assert_eq!(read.signatures[0].solid_bytes(), 7);
        assert_eq!(read.data, set.data);
        // Data records need content and nothing after it.
        for damaged in [
            "d\tx\t-",
            "d\tx",
            "d\tx\tz8\textra",
            "d\tx\tq1",
            // A pointer over known bytes, in a form data does not hold, or
            // without a target.
            "d\tx\tw........07,q1=0=y",
            "d\tx\tw........07,s0=0=y",
            "d\tx\tw........07,q0=0",
            // Before the place: only its address-sized slot.
            "d\tx\tw........07,q-4=0=y",
            "d\tx\tw........07,u-8=0=y",
        ] {
            let changed = text.replacen(
                "d\ttable\tw................07,q-8=0=??_R4x@@6B@,q0=-16=vt%3Ax",
                damaged,
                1,
            );
            assert!(parse(&changed).is_err(), "{damaged}");
        }
        // A record without the fields column (an older set) reads as one
        // whose fields are not recorded, as does `!`.
        let line = text.lines().find(|line| line.starts_with("f\t")).unwrap();
        let (older, _) = line.rsplit_once('\t').unwrap();
        for record in [older.to_owned(), format!("{older}\t!")] {
            let changed = text.replace(line, &record);
            assert_eq!(parse(&changed).unwrap().signatures[0].fields, None);
        }
        let empty = text.replace(line, &format!("{older}\t-"));
        assert_eq!(
            parse(&empty).unwrap().signatures[0].fields,
            Some(Vec::new())
        );
        for damaged in [
            "5:4:q12:-",
            "5:4:-:-",
            "99:4:-:x",
            "5:4:r1:-",
            "5:4:z0:-",
            "q5:0:-:x",
        ] {
            let changed = text.replace(line, &format!("{older}\t{damaged}"));
            assert!(parse(&changed).is_err(), "{damaged}");
        }
        assert!(parse(&text.replace(line, &format!("{line}\textra"))).is_err());
    }

    #[test]
    fn the_hash_ignores_masked_bytes_only() {
        let masks = vec![Mask {
            offset: 1,
            bits: vec![0x0f, 0],
        }];
        let a = masked_hash(&[1, 0x12, 0x34, 9], &masks);
        let b = masked_hash(&[1, 0xf2, 0x99, 9], &masks);
        let c = masked_hash(&[1, 0x13, 0x34, 9], &masks);
        assert_eq!(a, b);
        assert_ne!(a, c);
        let mut items = vec![
            Mask {
                offset: 3,
                bits: vec![0, 0],
            },
            Mask {
                offset: 2,
                bits: vec![0xf0, 0xff],
            },
        ];
        normalize_masks(&mut items, 4);
        assert_eq!(
            items,
            vec![Mask {
                offset: 2,
                bits: vec![0xf0, 0]
            }]
        );
    }

    #[test]
    fn damaged_sets_are_refused() {
        let text = write(&sample());
        for (from, to) in [
            ("zword-libsig\t1", "zword-libsig\t2"),
            ("zword-libsig\t1", "elf"),
            ("functions=1", "functions=2"),
            ("arch=x86_64", "arch=mips"),
            ("\t11\t", "\t0\t"),
            ("\t11\t", "\t99999999999\t"),
            ("5:00000000", "9:00000000"),
            ("5:00000000", "5:0000zz00"),
            ("5:str:4:", "5:jmp:4:"),
            ("5:str:4:", "50:str:4:"),
            ("%3B", "%3"),
        ] {
            assert!(text.contains(from), "{from}");
            let damaged = text.replacen(from, to, 1);
            assert!(parse(&damaged).is_err(), "{from} -> {to}");
        }
        // A prefix byte with a masked bit set.
        let damaged = text.replacen("554889e5e800000000", "554889e5e8ff000000", 1);
        assert!(parse(&damaged).is_err());
        // Random truncation never panics.
        for cut in 0..text.len() {
            let _ = parse(&text[..cut]);
        }
    }
}
