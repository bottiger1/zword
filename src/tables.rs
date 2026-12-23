//! Static data tables: arrays of records that a function names.
//!
//! A table is a data object (a symbol with a size, or an address a function
//! hands on with a count) made of equal records. Nothing in the file says
//! where one record ends. It is certain where a function walks the records
//! with a count it is given ([`loops`]) or the C library is told their size.
//! Without that, the size is likely where one size alone fits the data: no
//! column holds pointers in one row and numbers in another, and one column
//! holds a pointer in every row. Where several sizes fit, it is the smallest if
//! that divides all others; else no rows are shown.
//!
//! Words are read as the loader leaves them: a relative relocation's target,
//! not the zero the file stores. Of data the program can write they are only
//! the values in the file ([`writers`]).

pub(crate) mod compare;
pub(crate) mod evidence;
mod flow;
pub(crate) mod initialiser;
pub(crate) mod lookup;
mod loops;
pub mod show;
pub(crate) mod writers;

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    ops::Range,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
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
    /// A symbol this image does not define, by name, and what is added to
    /// its address; the name is empty where the relocation is of a kind not
    /// read here.
    Import(String, u64),
}

/// Eight bytes of a table.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Word {
    pub bytes: [u8; 8],
    pub pointer: Option<Pointer>,
    /// Bytes (by bit) that code was seen to store to at start-up; what is
    /// here is what the file holds.
    pub stored: u8,
}

impl Word {
    pub fn is_zero(&self) -> bool {
        self.pointer.is_none() && self.stored == 0 && self.bytes == [0; 8]
    }

    /// Not a pointer, and not zero.
    fn is_number(&self) -> bool {
        self.pointer.is_none() && self.bytes != [0; 8]
    }
}

/// Mark the bytes of `words`, read at `start`, that lie in one of `filled`.
pub(crate) fn mark(start: u64, words: &mut [Word], filled: &[Range<u64>]) {
    for at in filled.iter().flat_map(Clone::clone) {
        if let Some(at) = at.checked_sub(start)
            && let Some(word) = words.get_mut((at / 8) as usize)
        {
            word.stored |= 1 << (at % 8);
        }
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
    /// What is added to the address of a symbol not defined here, by slot.
    addends: HashMap<u64, u64>,
    /// What the loader makes read-only before any code of the image runs.
    relro: Range<u64>,
    /// Data the loader copies from another image.
    copied: Vec<u64>,
    /// Every pointer the data holds, as target and slot, sorted.
    pointers: OnceLock<Vec<(u64, u64)>>,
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
        let (bound, defined, addends) = if image.info.format == "elf" {
            match crate::classes::elf_symbol_relocations_with_addends(image) {
                Some((bound, defined, addends, all)) => {
                    complete &= all;
                    (bound, defined, addends)
                }
                None => {
                    complete = false;
                    Default::default()
                }
            }
        } else {
            Default::default()
        };
        let (copied, resolvers) = if image.info.format == "elf" {
            let (copied, resolvers) =
                crate::classes::elf_loader_actions(image).unwrap_or((Vec::new(), true));
            // An exported indirect function is bound by its symbol, by a
            // relocation that does not say that the loader calls a resolver.
            (
                copied,
                resolvers || !image.elf_indirect_functions(1).is_empty(),
            )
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
            addends,
            // The loader protects whole pages: what shares the last one with
            // other data stays writable. Code of the image that runs before
            // that may write all of it.
            relro: image
                .elf_relro_range()
                .filter(|_| !resolvers && !image.elf_starts_itself())
                .map_or(0..0, |range| range.start..range.end & !(PAGE - 1)),
            copied,
            pointers: OnceLock::new(),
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

    /// Whether the file holds the bytes `address` has in memory: not where
    /// it has none, nor where the loader copies them from another image.
    pub fn in_this_file(&self, address: u64) -> bool {
        self.in_file(address) && !self.is_copied(address)
    }

    /// Whether the loader copies what lies at `address` from another image.
    pub fn is_copied(&self, address: u64) -> bool {
        self.copied.iter().any(|copied| {
            *copied == address
                || self
                    .object_at(*copied)
                    .is_some_and(|object| object.contains(&address))
        })
    }

    /// Whether code of the image may write the byte: its segment is
    /// writable, and it lies in no page the loader makes read-only once it
    /// has relocated it, which it does before any initialiser runs.
    pub fn writable(&self, address: u64) -> bool {
        let segment = self.image.info.segments.iter().any(|segment| {
            segment.writable
                && segment.address <= address
                && address - segment.address < segment.memory_size
        });
        segment && !self.relro.contains(&address)
    }

    /// The pointers of the image's data to an address in `range`: target and
    /// slot.
    pub fn pointers_to(&self, range: &Range<u64>) -> &[(u64, u64)] {
        let all = self.pointers.get_or_init(|| {
            let mut out = Vec::new();
            for region in self.regions.iter().filter(|region| !region.executable) {
                let mut at = region.start.next_multiple_of(8);
                while at + 8 <= region.end && self.in_file(at) {
                    let end = (at + 64 * PAGE).min(region.end & !7);
                    for (word, slot) in self
                        .words(at..end)
                        .into_iter()
                        .flatten()
                        .zip((at..end).step_by(8))
                    {
                        if let Some(Pointer::To(target)) = word.pointer {
                            out.push((target, slot));
                        }
                    }
                    at = end;
                }
            }
            out.sort_unstable();
            out
        });
        let first = all.partition_point(|pointer| pointer.0 < range.start);
        let past = all.partition_point(|pointer| pointer.0 < range.end);
        &all[first..past]
    }

    /// Whether `address` lies in the global offset table.
    pub fn in_got(&self, address: u64) -> bool {
        self.region(address)
            .is_some_and(|region| region.name.starts_with(".got"))
    }

    /// Whether `address` lies in the stubs that jump through that table.
    pub fn in_stubs(&self, address: u64) -> bool {
        self.region(address)
            .is_some_and(|region| region.name.starts_with(".plt"))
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

    /// The sized data symbols that `address` lies in, or no more than `reach`
    /// bytes before or behind.
    pub fn objects_near(&self, address: u64, reach: u64) -> impl Iterator<Item = Range<u64>> + '_ {
        let past = self
            .objects
            .partition_point(|object| object.0 <= address.saturating_add(reach));
        // As many as there can be of a byte each in the reach, and more.
        self.objects[..past]
            .iter()
            .rev()
            .take(64 + 2 * reach as usize)
            .filter(move |object| object.1.saturating_add(reach) >= address)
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

    /// Where the names lie that `wanted` takes, by address.
    pub fn named<'a>(&'a self, wanted: &'a dyn Fn(&str) -> bool) -> impl Iterator<Item = u64> + 'a {
        self.names
            .iter()
            .filter(|(_, name)| wanted(name))
            .map(|(address, _)| *address)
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

    /// The first place in `range` where a name or a data symbol starts.
    pub fn first_start(&self, range: Range<u64>) -> Option<u64> {
        let name = self.names.range(range.start..).next().map(|name| name.0);
        let object = self.objects[self
            .objects
            .partition_point(|object| object.0 < range.start)..]
            .first()
            .map(|object| &object.0);
        name.into_iter()
            .chain(object)
            .min()
            .copied()
            .filter(|start| *start < range.end)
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
            stored: 0,
        };
        if let Some(target) = self.defined.get(&slot) {
            return to(*target);
        }
        if let Some(name) = self.bound.get(&slot) {
            return Word {
                bytes,
                pointer: Some(Pointer::Import(
                    name.clone(),
                    self.addends.get(&slot).copied().unwrap_or(0),
                )),
                stored: 0,
            };
        }
        let loaded = self.loader.loaded(slot, raw);
        match (loaded.relocation, loaded.value) {
            (Some(_), Some(target)) => to(target),
            (Some(_), None) => Word {
                bytes,
                pointer: Some(Pointer::Import(String::new(), 0)),
                stored: 0,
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

/// A count of the rows at an address, and how it is known.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Count {
    pub rows: u64,
    pub record: u64,
    pub how: How,
}

/// What says that a number counts rows, and of which size.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum How {
    /// The function at this address walks them.
    Loop(u64),
    /// The declaration of this function of the C library.
    Library(String),
}

impl How {
    fn text(&self) -> String {
        match self {
            Self::Loop(entry) => format!("the function at {entry:#x} walks them"),
            Self::Library(name) => format!("passed to {name}"),
        }
    }
}

/// What the code and the caller say of the table at one address.
#[derive(Debug, Clone, Default)]
pub(crate) struct Hints {
    pub counts: Vec<Count>,
    /// Numbers seen with the address, which may be anything.
    pub numbers: Vec<u64>,
    /// Places inside the object and the numbers seen with each.
    pub inside: Vec<(u64, u64)>,
    /// The number of rows the caller of the command states.
    pub asked: Option<u64>,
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

/// Whether records of `record` bytes, a size known from elsewhere, are in no
/// conflict with `words`: no column has pointers and numbers, or texts and
/// other pointers. Unlike [`fits`] it takes records without a pointer, but
/// not where they come in turns: where every second record lacks the text
/// that the others have, it is the rest of a record twice as long.
fn columns_agree(data: &Data, words: &[Word], record: u64) -> bool {
    let width = (record / 8) as usize;
    if width == 0 {
        return false;
    }
    let cells = |column: usize| words.iter().skip(column).step_by(width);
    let agree = (0..width).all(|column| {
        let (mut text, mut other, mut number) = (false, false, false);
        for word in cells(column) {
            match &word.pointer {
                Some(pointer) => match data.kind(pointer) {
                    Kind::Text => text = true,
                    Kind::Code | Kind::Data => other = true,
                    _ => {}
                },
                None => number |= word.is_number(),
            }
        }
        !(text && other || (text || other) && number)
    });
    let points = |column: usize| cells(column).map(|word| word.pointer.is_some());
    let has_pointer = (0..width).any(|column| points(column).any(|points| points));
    // Of a longer record there are two at least: one column has a pointer in
    // each part of it.
    let rows = words.len().div_ceil(width);
    agree
        && (!has_pointer
            || (2..=rows / 2).all(|turn| {
                (0..width).any(|column| {
                    (0..turn).all(|at| points(column).skip(at).step_by(turn).any(|points| points))
                })
            }))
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

/// The proof among `counts` that fits `room` bytes of records behind an
/// address, or an error where two of them disagree.
fn proof(counts: &[Count], room: u64) -> Result<Option<&Count>, String> {
    let mut fitting = counts
        .iter()
        .filter(|count| count.record.saturating_mul(count.rows) <= room);
    let Some(first) = fitting.next() else {
        return match counts.first() {
            Some(count) => Err(format!(
                "{} rows of {:#x} bytes ({}) are more than the data holds",
                count.rows,
                count.record,
                count.how.text()
            )),
            None => Ok(None),
        };
    };
    if let Some(other) = fitting.find(|other| other.record != first.record) {
        return Err(format!(
            "the code reads it as records of {:#x} bytes and of {:#x} bytes",
            first.record, other.record
        ));
    }
    let most = counts
        .iter()
        .filter(|count| count.record == first.record)
        .filter(|count| count.record.saturating_mul(count.rows) <= room)
        .max_by_key(|count| count.rows);
    Ok(most.or(Some(first)))
}

fn sizes(records: &[u64]) -> String {
    let mut out: Vec<String> = records
        .iter()
        .take(6)
        .map(|record| format!("{record:#x}"))
        .collect();
    if records.len() > 6 {
        out.push("more".to_owned());
    }
    out.join(", ")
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
    };
    if let Some((record, said)) = &hints.record {
        if !divides(*record) || !record.is_multiple_of(8) {
            return Err(format!(
                "records of {record:#x} bytes ({said}) do not divide the object of {size:#x} bytes"
            ));
        }
        if let Some(rows) = hints.asked
            && lead + record * rows > size
        {
            return Err(format!(
                "{rows} records of {record:#x} bytes do not fit the object of {size:#x} bytes"
            ));
        }
        return Ok(layout(*record, words, said.clone(), true));
    }
    if !words.iter().any(|word| word.pointer.is_some()) {
        return Err("no pointer in it shows where one record ends".to_owned());
    }
    if let Some(count) = proof(&hints.counts, size - lead)? {
        if !divides(count.record) || !count.record.is_multiple_of(8) {
            return Err(format!(
                "records of {:#x} bytes ({}) do not divide the object of {size:#x} bytes",
                count.record,
                count.how.text()
            ));
        }
        let basis = format!(
            "{} rows of {:#x} bytes from {address:#x} ({}) in the object of {size:#x} bytes",
            count.rows,
            count.record,
            count.how.text()
        );
        return Ok(layout(count.record, words, basis, true));
    }
    let mut fitting: Vec<(u64, usize)> = (1..=(size / 8).min(MAX_RECORD / 8))
        .map(|width| width * 8)
        .filter(|record| size.is_multiple_of(*record))
        .filter_map(|record| Some((record, fits(data, &words, record)?)))
        .collect();
    if let Some(rows) = hints.asked {
        fitting.retain(|(record, _)| divides(*record));
        fitting.retain(|(record, _)| {
            (size - lead).is_multiple_of(*record) && (size - lead) / record == rows
        });
        let Some(&(record, _)) = fitting.first() else {
            return Err(format!(
                "{rows} rows do not fit its size of {size:#x} bytes and its pointers"
            ));
        };
        let basis = format!("{rows} rows as asked, in the object of {size:#x} bytes");
        return Ok(layout(record, words, basis, false));
    }
    let Some(&(least, filled)) = fitting.first() else {
        return Err("no record size fits its pointers".to_owned());
    };
    if least == 8 {
        return Err("it is a row of pointers with nothing to tell records apart".to_owned());
    }
    if filled < MIN_PERIOD_ROWS {
        return Err(format!(
            "too few rows ({filled}) to tell the record size, and no code was seen that walks them with a count"
        ));
    }
    // A whole object of three and more equal parts is no single record; any
    // other multiple may be what the program calls one.
    let mut candidates: Vec<u64> = fitting
        .iter()
        .map(|(record, _)| *record)
        .filter(|record| *record != size)
        .collect();
    // The code names a row behind the first, with the number of rows from it
    // to the end: a place inside a record gives no such number.
    let told: Vec<u64> = candidates
        .iter()
        .copied()
        .filter(|record| {
            hints.inside.iter().any(|(place, number)| {
                let lead = place - object.start;
                lead != 0
                    && lead.is_multiple_of(*record)
                    && (size - lead).is_multiple_of(*record)
                    && (size - lead) / record == *number
            })
        })
        .collect();
    if let [record] = told[..]
        && record == least
    {
        candidates = told;
    }
    // Where the smallest divides all others, they are groups of its records.
    let grouped = candidates.len() > 1
        && divides(least)
        && candidates.iter().all(|record| record.is_multiple_of(least));
    let others = if grouped {
        candidates.split_off(1)
    } else {
        Vec::new()
    };
    if !candidates.iter().all(|record| divides(*record)) {
        return Err(format!(
            "records of {} bytes fit it, but the address is inside of one",
            sizes(&candidates)
        ));
    }
    if candidates.len() > 1 {
        return Err(format!(
            "records of {} bytes all fit it, and no code was seen that walks them with a count (a record size can be given with --record)",
            sizes(&candidates)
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
    let basis = if others.is_empty() {
        format!(
            "likely: {least:#x} bytes is the one record size that fits its pointers and its size of {size:#x} bytes"
        )
    } else {
        format!(
            "likely: {least:#x} bytes is the smallest record size that fits its pointers and its size of {size:#x} bytes; so do its multiples {}",
            sizes(&others)
        )
    };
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

/// The records at `address` where no symbol says where the object ends: the
/// count and the size have to come from the code or the caller. `is_start`
/// says whether something is known to start at an address, `cut` whether
/// something is between two and not where a record does.
fn counted_from(
    data: &Data,
    address: u64,
    hints: &Hints,
    is_start: &dyn Fn(u64) -> bool,
    cut: &dyn Fn(u64, u64, u64) -> bool,
) -> Result<Layout, String> {
    let end = data
        .region_end(address)
        .ok_or("no section holds the address")?;
    let room = (end - address).min(MAX_TABLE_BYTES);
    let read = |record: u64, rows: u64| -> Result<Vec<Word>, String> {
        let size = record.saturating_mul(rows);
        if size > room {
            return Err(format!(
                "{rows} records of {record:#x} bytes do not fit the data"
            ));
        }
        data.words(address..address + size)
            .ok_or_else(|| "its bytes could not be read".to_owned())
    };
    let layout = |record: u64, words: Vec<Word>, basis: String, proven: bool| Layout {
        start: address,
        record,
        words,
        first: 0,
        basis,
        proven,
    };
    // Nothing the image names by itself lies in one of the records.
    let whole = |record: u64, words: &[Word]| -> Result<(), String> {
        let after = address + 8 * words.len() as u64;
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
        Ok(())
    };
    let proven = proof(&hints.counts, room)?;
    if let Some((record, said)) = &hints.record {
        let (rows, how) = match (hints.asked, proven) {
            (Some(rows), _) => (rows, "as asked".to_owned()),
            (None, Some(count)) if count.record == *record => (count.rows, count.how.text()),
            _ => {
                return Err(
                    "no symbol gives its size and no code was seen that walks it with a count (the number of rows can be given with --count)"
                        .to_owned(),
                );
            }
        };
        let words = read(*record, rows)?;
        return Ok(layout(
            *record,
            words,
            format!("{said}, {rows} rows ({how})"),
            true,
        ));
    }
    if hints.asked.is_none()
        && let Some(count) = proven
    {
        if !count.record.is_multiple_of(8) {
            return Err("its records are no multiple of a pointer's size".to_owned());
        }
        let words = read(count.record, count.rows)?;
        if !words.iter().any(|word| word.pointer.is_some()) {
            return Err("no pointer is in it".to_owned());
        }
        whole(count.record, &words)?;
        let basis = format!(
            "{} rows of {:#x} bytes ({})",
            count.rows,
            count.record,
            count.how.text()
        );
        return Ok(layout(count.record, words, basis, true));
    }
    let numbers: Vec<u64> = match hints.asked {
        Some(rows) => vec![rows],
        None => hints
            .numbers
            .iter()
            .copied()
            .filter(|rows| *rows >= MIN_PERIOD_ROWS as u64)
            .collect(),
    };
    if numbers.is_empty() {
        return Err("no symbol gives its size and no count was seen with its address".to_owned());
    }
    // The first bytes rule out nearly every size, so little is read of what
    // is no table.
    let length = HEAD_BYTES.min(end - address) & !7;
    let head = data
        .words(address..address + length)
        .ok_or("its bytes could not be read")?;
    let text = head
        .iter()
        .take((MAX_LONE_RECORD / 8) as usize)
        .filter_map(|word| word.pointer.as_ref())
        .any(|pointer| data.kind(pointer) == Kind::Text);
    if !text {
        return Err(NO_TEXTS.to_owned());
    }
    let mut found: Vec<(u64, u64, Vec<Word>)> = Vec::new();
    for &rows in &numbers {
        for record in (1..=MAX_LONE_RECORD / 8).map(|width| width * 8) {
            let size = record.saturating_mul(rows);
            if size == 0 || size > room {
                break;
            }
            let good = |words: &[Word], rows: u64| {
                fits(data, words, record).is_some_and(|fitting| fitting as u64 == rows)
            };
            let sample = rows.min(length / record);
            if sample != 0 && !good(&head[..(sample * record / 8) as usize], sample) {
                continue;
            }
            if let Ok(words) = read(record, rows)
                && good(&words, rows)
                && has_texts(data, &words, record)
                && (hints.asked.is_some() || is_start(address + size))
            {
                found.push((record, rows, words));
            }
        }
    }
    let (record, rows, words) = match found.len() {
        0 => {
            return Err(
                "no code was seen that walks it with a count, and no record size fits its pointers, the numbers seen with it and the start of what follows"
                    .to_owned(),
            );
        }
        1 => found.remove(0),
        _ => {
            let records: Vec<u64> = found.iter().map(|found| found.0).collect();
            return Err(format!(
                "records of {} bytes all fit its pointers and the numbers seen with it",
                sizes(&records)
            ));
        }
    };
    whole(record, &words)?;
    // The number may be of something else. What lies between the address and
    // the next start then says the size only where no other one divides it.
    let size = record * rows;
    let others: Vec<u64> = (1..=MAX_LONE_RECORD / 8)
        .map(|width| width * 8)
        .filter(|other| *other < size && size.is_multiple_of(*other))
        .filter(|other| fits(data, &words, *other).is_some())
        .collect();
    let grouped =
        others.first() == Some(&record) && others.iter().all(|other| other.is_multiple_of(record));
    if hints.asked.is_none() && others.len() > 1 && !grouped {
        return Err(format!(
            "records of {} bytes all fit it, and no code was seen that walks them with a count",
            sizes(&others)
        ));
    }
    let basis = if hints.asked.is_some() {
        format!(
            "{rows} rows as asked, and {record:#x} bytes is the one record size that fits their pointers"
        )
    } else {
        format!(
            "likely: {rows} rows of {record:#x} bytes (the number is seen with the address) end where something else starts, and no smaller size fits their pointers"
        )
    };
    Ok(layout(record, words, basis, false))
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

/// The table at `address`.
pub(crate) fn table(
    data: &Data,
    address: u64,
    hints: &Hints,
    is_start: &dyn Fn(u64) -> bool,
    cut: &dyn Fn(u64, u64, u64) -> bool,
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
        return counted_from(data, address, hints, is_start, cut);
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
    let words = data
        .words(object.clone())
        .ok_or("its bytes could not be read")?;
    whole_object(data, object, words, address, hints)
}
