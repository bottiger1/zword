//! Static data tables: arrays of records that a function names.
//!
//! A table is a data object (a symbol with a size, or an address a function
//! hands on with a count) made of equal records. Nothing in the file says
//! where one record ends, so the record size is worked out from evidence:
//! the count the code stores or passes beside the address, the size of the
//! object, and where the loader puts pointers. A size is taken only when it
//! fits every word of the table (no column holds pointers in one row and
//! numbers in another, and one column holds a pointer in every row) and no
//! smaller one does. Anything less is reported as uncertain, without rows.
//!
//! Words are read as the loader leaves them: a relative relocation's target,
//! not the zero the file stores. Rows of a table that a static initialiser
//! fills come from that initialiser's stores ([`initialiser`]), where its
//! code runs in one line and says every byte; a byte it does not say is
//! unknown, not zero.

pub(crate) mod compare;
pub(crate) mod evidence;
pub(crate) mod initialiser;
pub(crate) mod lookup;
pub mod show;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
    path::Path,
    sync::{Arc, Mutex},
};

use crate::{
    data_refs::{self, Filter, Loader},
    function_index::{FunctionIndex, NameKind},
    image::Image,
    nav_format,
};

/// Bytes of one object read as a table.
pub(crate) const MAX_TABLE_BYTES: u64 = 4 << 20;
/// Largest record size looked for.
pub(crate) const MAX_RECORD: u64 = 4096;
/// Largest one where no symbol says where the data ends.
const MAX_LONE_RECORD: u64 = 1024;
const NO_TEXTS: &str = "no symbol gives its size, and no column of texts shows that it is a table";
/// Bytes read first of data whose end is not known.
const HEAD_BYTES: u64 = 2 * MAX_RECORD;
/// Rows (not empty) without which a repeat of pointers alone says nothing.
const MIN_PERIOD_ROWS: usize = 3;
/// Bytes of a string read to compare two.
const MAX_STRING_BYTES: usize = 64 * 1024;
/// Data symbols read.
const MAX_OBJECTS: usize = 1 << 21;
/// Bytes read at a time for text, and how many of these reads are kept.
const PAGE: u64 = 4096;
const MAX_PAGES: usize = 1024;
/// Addresses whose kind is kept.
const MAX_KINDS: usize = 1 << 16;
/// Characters from which text is taken as a string by itself.
const MIN_TEXT: usize = 4;

/// What the loader puts in a pointer-sized word.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pointer {
    /// An address of this image.
    To(u64),
    /// A symbol this image does not define, by name; empty where the
    /// relocation is of a kind not read here.
    Import(String),
}

/// Eight bytes of a table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    pub bytes: [u8; 8],
    pub pointer: Option<Pointer>,
    /// Bytes (by bit) whose value is not known.
    pub unknown: u8,
}

impl Word {
    pub fn is_zero(&self) -> bool {
        self.pointer.is_none() && self.unknown == 0 && self.bytes == [0; 8]
    }

    /// Not a pointer, and some byte is known not to be zero.
    fn is_number(&self) -> bool {
        self.pointer.is_none()
            && (0..8).any(|at| self.unknown & (1 << at) == 0 && self.bytes[at] != 0)
    }
}

/// What the image says a word points to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Code,
    /// Text of [`MIN_TEXT`] characters or more.
    Text,
    /// Shorter text: a string only beside others.
    ShortText,
    Data,
    Import,
}

struct Region {
    name: String,
    start: u64,
    end: u64,
    executable: bool,
}

/// The data of one image: words as loaded, objects and names.
pub(crate) struct Data {
    pub image: Arc<Image>,
    loader: Loader,
    /// Slots bound to a symbol, and those of symbols defined here.
    bound: HashMap<u64, String>,
    defined: HashMap<u64, u64>,
    /// Every relocation of the image was read.
    complete: bool,
    /// Sized data symbols: start and end, sorted.
    objects: Vec<(u64, u64)>,
    regions: Vec<Region>,
    /// Data names by address (the first of several).
    names: BTreeMap<u64, String>,
    /// Names given to more than one place.
    shared: HashSet<String>,
    /// Pages of the file read for text, and what addresses hold: the same
    /// pointers are asked about for each record size tried.
    pages: Mutex<HashMap<u64, Arc<[u8]>>>,
    kinds: Mutex<HashMap<u64, Kind>>,
}

/// Whether tables are read in images of this kind at all.
pub(crate) fn is_read(image: &Image) -> bool {
    image.info.architecture == "x86_64" && matches!(image.info.format.as_str(), "elf" | "pe")
}

impl Data {
    /// `None` for an image tables are not read in: only x86-64 ELF and PE.
    pub fn new(
        root: &Path,
        snapshot: &Path,
        image: &Arc<Image>,
        index: &FunctionIndex,
    ) -> Option<Self> {
        if !is_read(image) {
            return None;
        }
        let Ok(nav_format::Opened::Image(mut source, _)) =
            nav_format::open_analysis(root, snapshot)
        else {
            return None;
        };
        let layout = nav_format::parse(&mut source).ok().flatten()?;
        // An ELF image's allocated sections, zero-filled ones included and
        // the per-thread templates left out; a PE image's sections are its
        // segments.
        let regions: Vec<Region> = match &layout.details {
            nav_format::Details::Elf(elf) => elf
                .sections
                .iter()
                .filter(|section| section.flags & 2 != 0 && section.flags & 0x400 == 0)
                .filter(|section| section.address != 0 && section.size != 0)
                .map(|section| Region {
                    name: section.name.clone(),
                    start: section.address,
                    end: section.address.saturating_add(section.size),
                    executable: section.flags & 4 != 0,
                })
                .collect(),
            _ => image
                .info
                .segments
                .iter()
                .filter(|segment| segment.readable && segment.memory_size != 0)
                .map(|segment| Region {
                    name: segment.name.clone().unwrap_or_default(),
                    start: segment.address,
                    end: segment.address.saturating_add(segment.memory_size),
                    executable: segment.executable,
                })
                .collect(),
        };
        let loader = data_refs::relocations(image, Some(&mut source));
        let mut complete = loader.filter != Filter::Incomplete;
        let (bound, defined) = if image.info.format == "elf" {
            match crate::classes::elf_symbol_relocations(image) {
                Some((bound, defined, all)) => {
                    complete &= all;
                    (bound, defined)
                }
                None => {
                    complete = false;
                    Default::default()
                }
            }
        } else {
            Default::default()
        };
        let mut names = BTreeMap::new();
        let mut places: HashMap<&str, u64> = HashMap::new();
        let mut shared = HashSet::new();
        for ordinal in 0..index.name_count() {
            let name = index.name(ordinal);
            if name.kind == NameKind::Data && !name.name.is_empty() {
                if *places.entry(name.name).or_insert(name.address) != name.address {
                    shared.insert(name.name.to_owned());
                }
                names
                    .entry(name.address)
                    .or_insert_with(|| name.name.to_owned());
            }
        }
        Some(Self {
            image: Arc::clone(image),
            loader,
            bound,
            defined,
            complete,
            objects: image.data_objects(MAX_OBJECTS),
            regions,
            names,
            shared,
            pages: Mutex::default(),
            kinds: Mutex::default(),
        })
    }

    pub fn complete(&self) -> bool {
        self.complete
    }

    fn region(&self, address: u64) -> Option<&Region> {
        self.regions
            .iter()
            .find(|region| region.start <= address && address < region.end)
    }

    pub fn region_named(&self, name: &str) -> Option<Range<u64>> {
        let mut found = self.regions.iter().filter(|region| region.name == name);
        let region = found.next()?;
        found.next().is_none().then_some(region.start..region.end)
    }

    /// Whether data lies at `address`: mapped, and not in a section of code.
    pub fn is_data(&self, address: u64) -> bool {
        self.region(address)
            .is_some_and(|region| !region.executable)
    }

    pub fn region_end(&self, address: u64) -> Option<u64> {
        self.region(address).map(|region| region.end)
    }

    /// Whether a running program may write the byte: its segment is
    /// writable, and it lies in no section that is read-only once relocated.
    pub fn writable(&self, address: u64) -> bool {
        let segment = self.image.info.segments.iter().any(|segment| {
            segment.writable
                && segment.address <= address
                && address - segment.address < segment.memory_size
        });
        segment
            && !self.region(address).is_some_and(|region| {
                matches!(
                    region.name.as_str(),
                    ".data.rel.ro" | ".init_array" | ".fini_array"
                )
            })
    }

    /// Whether the file holds the byte (the loader zero-fills the others).
    pub fn in_file(&self, address: u64) -> bool {
        self.image.info.segments.iter().any(|segment| {
            segment.address <= address
                && address - segment.address < segment.file_size.min(segment.memory_size)
        })
    }

    /// The smallest sized data symbol that holds `address`.
    pub fn object_at(&self, address: u64) -> Option<Range<u64>> {
        let past = self.objects.partition_point(|object| object.0 <= address);
        self.objects[..past]
            .iter()
            .rev()
            .take(64)
            .filter(|object| address < object.1)
            .min_by_key(|object| object.1 - object.0)
            .map(|object| object.0..object.1)
    }

    /// The name at `address`, or that of the object it lies in, and the
    /// offset from it.
    pub fn name_of(&self, address: u64) -> Option<(&str, u64)> {
        if let Some(name) = self.names.get(&address) {
            return Some((name, 0));
        }
        let object = self.object_at(address)?;
        let name = self.names.get(&object.start)?;
        Some((name, address - object.start))
    }

    /// Whether the image gives the name to one place only.
    pub fn one_place(&self, name: &str) -> bool {
        !self.shared.contains(name)
    }

    /// Whether a name or a data symbol starts at `address`.
    pub fn starts(&self, address: u64) -> bool {
        self.names.contains_key(&address)
            || self
                .objects
                .binary_search_by_key(&address, |object| object.0)
                .is_ok()
    }

    /// The slots of the global offset table that hold an address in `range`.
    fn slots_to(&self, range: &Range<u64>) -> Vec<u64> {
        self.defined
            .iter()
            .filter(|(_, target)| range.contains(target))
            .map(|(slot, _)| *slot)
            .filter(|slot| {
                self.region(*slot)
                    .is_some_and(|region| region.name.starts_with(".got"))
            })
            .collect()
    }

    /// The word at `slot` as the loader leaves it. `None` where no segment
    /// holds it or its bytes cannot be read.
    pub fn word(&self, slot: u64) -> Option<Word> {
        self.words(slot..slot.checked_add(8)?)?.pop()
    }

    /// The words of a range, whose start and length are multiples of eight.
    pub fn words(&self, range: Range<u64>) -> Option<Vec<Word>> {
        let length = range.end.checked_sub(range.start)?;
        if !range.start.is_multiple_of(8) || length % 8 != 0 || length > MAX_TABLE_BYTES {
            return None;
        }
        let segment = self.image.info.segments.iter().find(|segment| {
            segment.readable
                && segment.address <= range.start
                && range.end - segment.address <= segment.memory_size
        })?;
        // Bytes past the file's are zero at load.
        let backed_end = segment.address + segment.file_size.min(segment.memory_size);
        let mut bytes = Vec::with_capacity(length as usize);
        while range.start + (bytes.len() as u64) < range.end.min(backed_end) {
            let at = range.start + bytes.len() as u64;
            let want = (range.end.min(backed_end) - at).min(4096) as usize;
            let read = self.image.read_mapped_bytes(at, want).ok()?;
            if read.bytes.len() != want {
                return None;
            }
            bytes.extend_from_slice(&read.bytes);
        }
        bytes.resize(length as usize, 0);
        Some(
            bytes
                .as_chunks::<8>()
                .0
                .iter()
                .enumerate()
                .map(|(at, bytes)| self.loaded(range.start + 8 * at as u64, *bytes))
                .collect(),
        )
    }

    fn loaded(&self, slot: u64, bytes: [u8; 8]) -> Word {
        let raw = u64::from_le_bytes(bytes);
        let to = |target: u64| Word {
            bytes: target.to_le_bytes(),
            pointer: Some(Pointer::To(target)),
            unknown: 0,
        };
        if let Some(target) = self.defined.get(&slot) {
            return to(*target);
        }
        if let Some(name) = self.bound.get(&slot) {
            return Word {
                bytes,
                pointer: Some(Pointer::Import(name.clone())),
                unknown: 0,
            };
        }
        let loaded = self.loader.loaded(slot, raw);
        match (loaded.relocation, loaded.value) {
            (Some(_), Some(target)) => to(target),
            (Some(_), None) => Word {
                bytes,
                pointer: Some(Pointer::Import(String::new())),
                unknown: 0,
            },
            // An image at a fixed address has no relocations: a number that
            // is an address of one of its sections is taken as a pointer.
            (None, _)
                if self.loader.filter == Filter::NotApplicable && self.region(raw).is_some() =>
            {
                to(raw)
            }
            _ => Word {
                bytes,
                ..Word::default()
            },
        }
    }

    pub fn kind(&self, pointer: &Pointer) -> Kind {
        let Pointer::To(target) = pointer else {
            return Kind::Import;
        };
        if let Some(kind) = self
            .kinds
            .lock()
            .ok()
            .and_then(|kinds| kinds.get(target).copied())
        {
            return kind;
        }
        let kind = self.kind_at(*target);
        if let Ok(mut kinds) = self.kinds.lock() {
            if kinds.len() >= MAX_KINDS {
                kinds.clear();
            }
            kinds.insert(*target, kind);
        }
        kind
    }

    /// The bytes the file holds from `address` to the end of its page.
    fn page(&self, address: u64) -> Option<(Arc<[u8]>, usize)> {
        let start = address & !(PAGE - 1);
        let kept = self
            .pages
            .lock()
            .ok()
            .and_then(|pages| pages.get(&start).cloned());
        let page = match kept {
            Some(page) => page,
            // A mapping may start inside a page.
            None => match self.image.read_mapped_prefix(start, PAGE as usize) {
                Ok(read) => {
                    let page: Arc<[u8]> = read.bytes.into();
                    if let Ok(mut pages) = self.pages.lock() {
                        if pages.len() >= MAX_PAGES {
                            pages.clear();
                        }
                        pages.insert(start, Arc::clone(&page));
                    }
                    page
                }
                Err(_) => {
                    let most = (start + PAGE - address) as usize;
                    let read = self.image.read_mapped_prefix(address, most).ok()?;
                    return Some((read.bytes.into(), 0));
                }
            },
        };
        let at = (address - start) as usize;
        (at < page.len()).then_some((page, at))
    }

    fn kind_at(&self, target: u64) -> Kind {
        let target = &target;
        if !self.is_data(*target) {
            return if self.image.is_executable_address(*target) {
                Kind::Code
            } else {
                Kind::Data
            };
        }
        // A named object is that object, whatever its bytes read as.
        if self.names.contains_key(target) || self.writable(*target) {
            return Kind::Data;
        }
        match self.text(*target) {
            Some(text) if text.chars().count() >= MIN_TEXT => Kind::Text,
            Some(_) => Kind::ShortText,
            None => Kind::Data,
        }
    }

    /// The whole NUL-terminated text at `address`: printable, and no longer
    /// than [`MAX_STRING_BYTES`].
    pub fn text(&self, address: u64) -> Option<String> {
        let mut bytes = Vec::new();
        loop {
            let (page, at) = self.page(address + bytes.len() as u64)?;
            let read = &page[at..];
            if let Some(end) = read.iter().position(|byte| *byte == 0) {
                bytes.extend_from_slice(&read[..end]);
                break;
            }
            if read.is_empty() || bytes.len() >= MAX_STRING_BYTES {
                return None;
            }
            bytes.extend_from_slice(read);
            // Words that cannot be text need no more than their first bytes.
            if !printable(&bytes[..bytes.len().min(64)]) {
                return None;
            }
        }
        if !printable(&bytes) {
            return None;
        }
        // A word the loader fills is no text, whatever the file holds there:
        // zeros read as the end of one.
        let end = address + bytes.len() as u64;
        for slot in [address & !7, end & !7] {
            if self.word(slot).is_some_and(|word| word.pointer.is_some()) {
                return None;
            }
        }
        String::from_utf8(bytes).ok()
    }
}

fn printable(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|&byte| byte >= 0x20 && byte != 0x7f || matches!(byte, b'\t' | b'\n' | b'\r'))
}

/// A count the code gives with an address, and how.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Count {
    pub rows: u64,
    pub how: How,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum How {
    /// Given by the caller of the command.
    Asked,
    /// Stored within 16 bytes of where the address is stored.
    Stored,
    /// Passed to the same call as the address.
    Passed,
}

impl How {
    fn text(self) -> &'static str {
        match self {
            Self::Asked => "given",
            Self::Stored => "stored beside the address",
            Self::Passed => "passed with the address",
        }
    }
}

/// What the code says of the table at one address.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hints {
    pub counts: Vec<Count>,
    /// Constants the code adds to a register.
    pub steps: Vec<u64>,
    /// The record size the caller or a saved type states.
    pub record: Option<(u64, String)>,
}

/// The records of a table.
#[derive(Debug, Clone)]
pub(crate) struct Layout {
    /// The first record, empty ones included.
    pub start: u64,
    pub record: u64,
    pub words: Vec<Word>,
    /// The record the address names.
    pub first: usize,
    /// What the record size and the number of rows rest on.
    pub basis: String,
    /// They rest on more than the repeat of pointers.
    pub proven: bool,
    /// The static initialiser the words come from.
    pub filled_by: Option<u64>,
}

impl Layout {
    pub fn rows(&self) -> usize {
        self.words.len() / self.width()
    }

    /// Words of a record.
    pub fn width(&self) -> usize {
        (self.record / 8) as usize
    }

    pub fn row(&self, at: usize) -> &[Word] {
        &self.words[at * self.width()..][..self.width()]
    }

    pub fn is_empty_row(&self, at: usize) -> bool {
        self.row(at).iter().all(Word::is_zero)
    }
}

/// Whether records of `record` bytes fit `words`: no column with pointers
/// and numbers, none with text and code or other data, no empty record between others, and
/// a column with a pointer in every record that is not empty. Gives the
/// number of records that are not empty.
fn fits(data: &Data, words: &[Word], record: u64) -> Option<usize> {
    let width = (record / 8) as usize;
    if width == 0 || words.is_empty() || !words.len().is_multiple_of(width) {
        return None;
    }
    let empty = |row: &[Word]| row.iter().all(Word::is_zero);
    let rows: Vec<&[Word]> = words.chunks_exact(width).collect();
    let first = rows.iter().position(|row| !empty(row))?;
    let last = rows.iter().rposition(|row| !empty(row))?;
    let rows = &rows[first..=last];
    // Row by row, so a size that does not fit fails after a few rows.
    let mut pointers = vec![0_usize; width];
    let mut numbers = vec![false; width];
    for (at, row) in rows.iter().enumerate() {
        if empty(row) {
            return None;
        }
        let mut full = false;
        for (column, word) in row.iter().enumerate() {
            if word.pointer.is_some() {
                pointers[column] += 1;
            } else if word.is_number() {
                numbers[column] = true;
            }
            if pointers[column] > 0 && numbers[column] {
                return None;
            }
            full |= pointers[column] == at + 1;
        }
        if !full {
            return None;
        }
    }
    for column in (0..width).filter(|column| pointers[*column] > 0) {
        let (mut text, mut other) = (false, false);
        for pointer in rows.iter().filter_map(|row| row[column].pointer.as_ref()) {
            match data.kind(pointer) {
                Kind::Text => text = true,
                Kind::Code | Kind::Data => other = true,
                _ => {}
            }
        }
        if text && other {
            return None;
        }
    }
    Some(rows.len())
}

/// The records of `words`, the object `object` that holds `address`, or why
/// they are not certain.
fn whole_object(
    data: &Data,
    object: Range<u64>,
    words: Vec<Word>,
    address: u64,
    hints: &Hints,
) -> Result<Layout, String> {
    let size = object.end - object.start;
    let lead = address - object.start;
    let divides =
        |record: u64| record != 0 && size.is_multiple_of(record) && lead.is_multiple_of(record);
    let layout = |record: u64, words: Vec<Word>, basis: String, proven: bool| Layout {
        start: object.start,
        record,
        words,
        first: (lead / record) as usize,
        basis,
        proven,
        filled_by: None,
    };
    if let Some((record, said)) = &hints.record {
        if !divides(*record) || !record.is_multiple_of(8) {
            return Err(format!(
                "records of {record:#x} bytes ({said}) do not divide the object of {size:#x} bytes"
            ));
        }
        return Ok(layout(*record, words, said.clone(), true));
    }
    if !words.iter().any(|word| word.pointer.is_some()) {
        return Err("no pointer in it shows where one record ends".to_owned());
    }
    let fitting: Vec<(u64, usize)> = (1..=(size / 8).min(MAX_RECORD / 8))
        .map(|width| width * 8)
        .filter(|record| divides(*record))
        .filter_map(|record| Some((record, fits(data, &words, record)?)))
        .collect();
    let Some(&(least, filled)) = fitting.first() else {
        return Err("no record size fits its pointers".to_owned());
    };
    // A count holds for a record size when the records it leaves out are
    // empty.
    let counted = |record: u64| {
        let width = (record / 8) as usize;
        let first = (lead / record) as usize;
        let rows = words.len() / width;
        let used = words
            .chunks_exact(width)
            .filter(|row| !row.iter().all(Word::is_zero))
            .count();
        hints.counts.iter().find(|count| {
            usize::try_from(count.rows).is_ok_and(|count| {
                // Rows that fill the object give the record size by
                // themselves; one row alone, or empty space behind a few,
                // gives nothing.
                let told = if first + count == rows {
                    rows > 1
                } else {
                    used >= MIN_PERIOD_ROWS
                };
                count > 0
                    && told
                    && first + count <= rows
                    && words[(first + count) * width..].iter().all(Word::is_zero)
            })
        })
    };
    if let Some(count) = counted(least) {
        let basis = format!(
            "{} rows ({}) fill the object of {size:#x} bytes, and its pointers repeat every {least:#x} bytes",
            count.rows,
            count.how.text()
        );
        return Ok(layout(least, words, basis, true));
    }
    // A larger record that the count fits is two or more of the least one:
    // which is meant, only a step of that size in the code tells.
    let larger = fitting[1..]
        .iter()
        .find_map(|(record, _)| Some((*record, counted(*record)?)));
    if let Some((record, count)) = larger {
        if hints.steps.contains(&record) {
            let basis = format!(
                "{} rows ({}) fill the object of {size:#x} bytes, and the code steps by {record:#x} bytes",
                count.rows,
                count.how.text()
            );
            return Ok(layout(record, words, basis, true));
        }
        return Err(format!(
            "it reads as {} records of {record:#x} bytes or as records of {least:#x} bytes",
            count.rows
        ));
    }
    if least == 8 {
        return Err("it is a row of pointers with nothing to tell records apart".to_owned());
    }
    if filled < MIN_PERIOD_ROWS {
        return Err(format!(
            "too few rows ({filled}) to tell the record size, and no count was seen with its address"
        ));
    }
    // A smaller size may fit but for empty records between others.
    let sparse = (1..least / 8).map(|width| width * 8).find(|record| {
        divides(*record) && {
            let rows: Vec<Word> = words
                .chunks_exact((*record / 8) as usize)
                .filter(|row| !row.iter().all(Word::is_zero))
                .flatten()
                .cloned()
                .collect();
            fits(data, &rows, *record).is_some()
        }
    });
    if let Some(record) = sparse {
        return Err(format!(
            "it reads as records of {least:#x} bytes, or of {record:#x} bytes with empty ones between"
        ));
    }
    let basis = format!("likely: its pointers repeat every {least:#x} bytes; no count was seen");
    Ok(layout(least, words, basis, false))
}

/// Whether records of `record` bytes have a column of texts: long ones in
/// most rows, and texts in all.
fn has_texts(data: &Data, words: &[Word], record: u64) -> bool {
    let width = (record / 8) as usize;
    (0..width).any(|column| {
        let kinds: Vec<Option<Kind>> = words
            .iter()
            .skip(column)
            .step_by(width)
            .map(|word| word.pointer.as_ref().map(|pointer| data.kind(pointer)))
            .collect();
        let long = kinds
            .iter()
            .filter(|kind| **kind == Some(Kind::Text))
            .count();
        2 * long > kinds.len()
            && kinds
                .iter()
                .all(|kind| matches!(kind, Some(Kind::Text | Kind::ShortText)))
    })
}

/// The records at `address` where nothing says where the object ends: a
/// count, and the one record size that fits it. `cut` says whether something
/// is known to start between two addresses and not where a record does.
fn counted_from(
    data: &Data,
    address: u64,
    hints: &Hints,
    is_start: &dyn Fn(u64) -> bool,
    cut: &dyn Fn(u64, u64, u64) -> bool,
    fill: &Fill<'_>,
) -> Result<Layout, String> {
    let end = data
        .region_end(address)
        .ok_or("no section holds the address")?;
    let mut found: Vec<(u64, &Count, Vec<Word>, Option<u64>)> = Vec::new();
    let records: Vec<u64> = match &hints.record {
        Some((record, _)) => vec![*record],
        None => (1..=MAX_LONE_RECORD / 8).map(|width| width * 8).collect(),
    };
    // The first bytes rule out nearly every size, so little is read of what
    // is no table.
    let length = HEAD_BYTES.min(end - address) & !7;
    let mut head = data
        .words(address..address + length)
        .ok_or("its bytes could not be read")?;
    fill(address, &mut head)?;
    let text = head
        .iter()
        .take((MAX_LONE_RECORD / 8) as usize)
        .filter_map(|word| word.pointer.as_ref())
        .any(|pointer| data.kind(pointer) == Kind::Text);
    if hints.record.is_none() && !text {
        return Err(NO_TEXTS.to_owned());
    }
    for count in &hints.counts {
        for &record in &records {
            let size = record.saturating_mul(count.rows);
            if size == 0 || size > (end - address).min(MAX_TABLE_BYTES) || !record.is_multiple_of(8)
            {
                continue;
            }
            let good = |words: &[Word], rows: u64| {
                hints.record.is_some()
                    || fits(data, words, record).is_some_and(|fitting| fitting as u64 == rows)
            };
            let sample = count.rows.min(length / record);
            if sample != 0 && !good(&head[..(sample * record / 8) as usize], sample) {
                continue;
            }
            let Some(mut words) = data.words(address..address + size) else {
                continue;
            };
            let by = fill(address, &mut words)?;
            if good(&words, count.rows)
                && !found
                    .iter()
                    .any(|other| other.0 == record && other.1.rows == count.rows)
            {
                found.push((record, count, words, by));
            }
        }
    }
    if hints.counts.is_empty() {
        return Err("no symbol gives its size and no count was seen with its address".to_owned());
    }
    if hints.record.is_none() && !found.is_empty() {
        // A constructor stores a table of virtual functions with a small
        // number beside it as well: only names in the rows tell a table of
        // records from one.
        found.retain(|(record, _, words, _)| has_texts(data, words, *record));
        if found.is_empty() {
            return Err(NO_TEXTS.to_owned());
        }
    }
    if found.len() > 1 {
        let stepped: Vec<_> = found
            .iter()
            .filter(|found| hints.steps.contains(&found.0))
            .cloned()
            .collect();
        if stepped.len() == 1 {
            found = stepped;
        }
    }
    let (record, count, words, filled_by) = match found.len() {
        0 => return Err("no record size fits its pointers and the count seen with it".to_owned()),
        1 => found.remove(0),
        _ => {
            return Err(format!(
                "records of {:#x} and of {:#x} bytes both fit its pointers and count",
                found[0].0, found[1].0
            ));
        }
    };
    if hints.record.is_none() {
        let after = address + record * count.rows;
        let within = words.iter().any(|word| match word.pointer {
            Some(Pointer::To(target)) => {
                address < target && target < after && !(target - address).is_multiple_of(record)
            }
            _ => false,
        });
        if within || cut(address + record, after, record) {
            return Err(format!(
                "records of {record:#x} bytes would run over data that the image names by itself"
            ));
        }
    }
    if hints.record.is_none() && count.rows < 2 {
        return Err("one row does not show where a record ends".to_owned());
    }
    let after = address + record * count.rows;
    // Rows of the same form behind the last one, with nothing to say that
    // another object starts there: the count may be of something else.
    let goes_on = hints.record.is_none()
        && !is_start(after)
        && after + record <= end
        && data.words(after..after + record).is_some_and(|next| {
            let mut all = words.clone();
            all.extend(next.iter().cloned());
            !next.iter().all(Word::is_zero)
                && fits(data, &all, record).is_some_and(|rows| rows as u64 == count.rows + 1)
        });
    if goes_on {
        return Err(format!(
            "{} rows ({}) fit, but the data goes on in the same form after them",
            count.rows,
            count.how.text()
        ));
    }
    let basis = match &hints.record {
        Some((_, said)) => format!("{said}, {} rows {}", count.rows, count.how.text()),
        None => format!(
            "{} rows ({}), and {record:#x} bytes is the one record size that fits their pointers",
            count.rows,
            count.how.text()
        ),
    };
    // Two rows of some size always fit a pointer or two that lie apart.
    let proven = hints.record.is_some()
        || hints.steps.contains(&record)
        || (count.rows >= 3 && is_start(after));
    let basis = if proven {
        basis
    } else {
        format!("likely: {basis}")
    };
    Ok(Layout {
        start: address,
        record,
        words,
        first: 0,
        basis,
        proven,
        filled_by,
    })
}

/// Names that are the compiler's own tables, shown elsewhere.
fn compiler_made(name: &str) -> bool {
    [
        "_ZTV",
        "_ZTI",
        "_ZTS",
        "_ZTT",
        "_ZTC",
        "_ZGV",
        "??_7",
        "??_8",
        "??_R",
        "_GLOBAL_OFFSET",
        "_DYNAMIC",
    ]
    .iter()
    .any(|prefix| name.starts_with(prefix))
}

/// Puts what a static initialiser stores (see [`initialiser`]) into words read
/// at an address, and gives the initialiser. An error where one stores there
/// and what it leaves is not known.
pub(crate) type Fill<'f> = dyn Fn(u64, &mut [Word]) -> Result<Option<u64>, String> + 'f;

/// The table at `address`.
pub(crate) fn table(
    data: &Data,
    address: u64,
    hints: &Hints,
    is_start: &dyn Fn(u64) -> bool,
    cut: &dyn Fn(u64, u64, u64) -> bool,
    fill: &Fill<'_>,
) -> Result<Layout, String> {
    if !data.complete() {
        return Err("the image's relocations were not read in full".to_owned());
    }
    if !data.is_data(address) {
        return Err("no data section holds the address".to_owned());
    }
    if !address.is_multiple_of(8) {
        return Err("the address is not aligned as a record with pointers is".to_owned());
    }
    let Some(object) = data.object_at(address) else {
        return counted_from(data, address, hints, is_start, cut, fill);
    };
    if data
        .name_of(object.start)
        .is_some_and(|(name, _)| compiler_made(name))
    {
        return Err("it is a table the compiler made".to_owned());
    }
    let size = object.end - object.start;
    if !object.start.is_multiple_of(8) || !size.is_multiple_of(8) {
        return Err("its size is no multiple of a pointer's".to_owned());
    }
    if size > MAX_TABLE_BYTES {
        return Err(format!("it is larger than {MAX_TABLE_BYTES:#x} bytes"));
    }
    let mut words = data
        .words(object.clone())
        .ok_or("its bytes could not be read")?;
    let filled_by = fill(object.start, &mut words)?;
    let mut layout = whole_object(data, object, words, address, hints)?;
    layout.filled_by = filled_by;
    Ok(layout)
}
