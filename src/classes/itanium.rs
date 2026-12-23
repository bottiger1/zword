//! Itanium C++ ABI RTTI (ELF, Mach-O, and PE images built by MinGW).
//!
//! A typeinfo object of a polymorphic class starts with a pointer to the
//! vtable of `__cxxabiv1::__class_type_info`, `__si_class_type_info` or
//! `__vmi_class_type_info` (plus 16) and a pointer to its mangled name:
//!
//! ```text
//! __class_type_info:     vptr, name
//! __si_class_type_info:  vptr, name, base typeinfo
//! __vmi_class_type_info: vptr, name, u32 flags, u32 base_count,
//!                        { base typeinfo, i64 offset_flags }[base_count]
//!                        (offset = offset_flags >> 8; bit 0 virtual,
//!                        bit 1 public)
//! vtable:                [vbase and vcall offsets], offset_to_top,
//!                        typeinfo, slot 0 (the address point), slot 1, ...
//! ```
//!
//! Typeinfo objects are found where the image says so: a slot the loader
//! binds to one of those three vtables (an ELF relocation, a Mach-O bind,
//! a MinGW pseudo-relocation), a `_ZTI` symbol, or a word equal to one of
//! those vtables plus 16 when the image defines them (static linking). A
//! vtable is a typeinfo pointer preceded by an offset-to-top word (zero or
//! negative, not itself a pointer).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::{
    Abi, Base, Class, ClassModel, Data, Groups, LONG_NAME, MAX_BASES, MAX_CLASSES, MAX_SLOTS,
    MAX_VTABLES, SlotTarget, Source, Symbols, Vtable, demangle,
};
use crate::image::Image;

const CLASS: &str = "_ZTVN10__cxxabiv117__class_type_infoE";
const SI_CLASS: &str = "_ZTVN10__cxxabiv120__si_class_type_infoE";
const VMI_CLASS: &str = "_ZTVN10__cxxabiv121__vmi_class_type_infoE";
/// Largest magnitude of an offset-to-top accepted.
const MAX_OFFSET_TO_TOP: i64 = 1 << 20;

/// The typeinfo kind a bound vtable symbol names.
fn kind_of(name: &str) -> Option<&'static str> {
    let name = name.split('@').next().unwrap_or(name);
    let name = name.strip_prefix("__imp_").unwrap_or(name);
    match name {
        CLASS => Some("class"),
        SI_CLASS => Some("si_class"),
        VMI_CLASS => Some("vmi_class"),
        _ => None,
    }
}

/// Whether a bound symbol is the run-time routine of a pure or deleted
/// virtual function.
pub(super) fn pure_routine(name: &str) -> bool {
    let name = name.split('@').next().unwrap_or(name);
    matches!(
        name.trim_start_matches('_'),
        "cxa_pure_virtual" | "cxa_deleted_virtual" | "purecall"
    )
}

/// A typeinfo name string as shown: `(shown, raw, demangled)`.
fn type_name(raw: &str) -> (String, bool) {
    // GCC marks a type local to a translation unit with a leading '*'.
    let body = raw.strip_prefix('*').unwrap_or(raw);
    match demangle::itanium_type(body) {
        Some(name) => (name, true),
        None => (raw.to_owned(), false),
    }
}

/// The class a `_ZTI` symbol names, for an imported base.
fn typeinfo_symbol_name(symbol: &str) -> Option<String> {
    let symbol = symbol.split('@').next().unwrap_or(symbol);
    let symbol = symbol.strip_prefix("__imp_").unwrap_or(symbol);
    let body = symbol.strip_prefix("_ZTI")?;
    demangle::itanium_type(body).or_else(|| Some(body.to_owned()))
}

/// MinGW's version 2 runtime pseudo-relocations: `{0, 0, 1}` then
/// `{sym, target, flags}` rows whose `sym` is an import address table slot.
/// A row whose slot is named by one of the typeinfo vtables binds its
/// target as an ELF relocation would.
pub(super) fn mingw_pseudo_relocations(data: &mut Data, symbols: &Symbols, base: u64) {
    if base == 0 {
        return;
    }
    let mut found = Vec::new();
    for (start, bytes) in &data.blocks {
        // Block addresses come from the section table: a block may sit at
        // the top of the address space.
        let (Some(first), Some(end)) = (
            start.checked_next_multiple_of(4),
            start.checked_add(bytes.len() as u64),
        ) else {
            continue;
        };
        let mut at = first;
        // `at + 24 <= end` holds inside the loop, so `at + n` for n <= 24
        // cannot overflow there.
        while at
            .checked_add(24)
            .is_some_and(|header_end| header_end <= end)
        {
            if data.u32(at) == Some(0) && data.u32(at + 4) == Some(0) && data.u32(at + 8) == Some(1)
            {
                let mut row = at + 12;
                let mut rows = 0;
                while rows < 1_000_000 {
                    if row.checked_add(12).is_none() {
                        break;
                    }
                    let (Some(sym), Some(target), Some(flags)) =
                        (data.u32(row), data.u32(row + 4), data.u32(row + 8))
                    else {
                        break;
                    };
                    // The image base is a header field: base + RVA may not fit.
                    let (Some(import), Some(slot)) = (
                        base.checked_add(u64::from(sym)),
                        base.checked_add(u64::from(target)),
                    ) else {
                        break;
                    };
                    let Some(slot_name) = symbols.imports.get(&import) else {
                        break;
                    };
                    if flags & 0xff == 64 {
                        found.push((slot, slot_name.to_owned()));
                    }
                    row += 12;
                    rows += 1;
                }
                if rows > 0 {
                    at = row;
                    continue;
                }
            }
            at += 4;
        }
    }
    for (target, name) in found {
        data.bound.insert(target, name);
    }
}

/// Typeinfo objects of the image, by address, with their kind.
fn typeinfos(data: &Data, symbols: &Symbols) -> BTreeMap<u64, &'static str> {
    let mut found = BTreeMap::new();
    for (&address, name) in &data.bound {
        if let Some(kind) = kind_of(name) {
            found.insert(address, kind);
        }
    }
    if let Some(table) = &data.fixups {
        for fixup in &table.fixups {
            if let crate::macho_fixups::FixupTarget::Bind { import, .. } = fixup.target
                && let Some(name) = table.import(import).and_then(|row| row.name.as_deref())
                && let Some(kind) = kind_of(name.strip_prefix('_').unwrap_or(name))
            {
                found.insert(fixup.location, kind);
            }
        }
    }
    // Static linking: the image defines the three vtables itself.
    let mut defined: HashMap<u64, &'static str> = HashMap::new();
    for (&address, names) in &symbols.data {
        for name in names {
            if let Some(kind) = kind_of(name) {
                defined.insert(address.wrapping_add(16), kind);
            }
        }
    }
    if !defined.is_empty() {
        for word in data.words() {
            if let Some(value) = data.pointer(word)
                && let Some(&kind) = defined.get(&value)
            {
                found.insert(word, kind);
            }
        }
    }
    // `_ZTI` symbols whose first word names a class kind.
    for (&address, names) in &symbols.data {
        if names.iter().any(|name| name.starts_with("_ZTI")) && !found.contains_key(&address) {
            let kind = data
                .bound(address)
                .and_then(kind_of)
                .or_else(|| data.pointer(address).and_then(|v| defined.get(&v).copied()));
            if let Some(kind) = kind {
                found.insert(address, kind);
            }
        }
    }
    found
}

/// What a base pointer of a typeinfo names.
enum BaseRef {
    Local(u64),
    Imported(String),
}

fn base_ref(data: &Data, at: u64) -> Option<BaseRef> {
    if data.defined.contains_key(&at) {
        return data.pointer(at).map(BaseRef::Local);
    }
    if let Some(name) = data.bound(at) {
        return Some(BaseRef::Imported(
            typeinfo_symbol_name(name).unwrap_or_else(|| name.to_owned()),
        ));
    }
    data.pointer(at).map(BaseRef::Local)
}

/// A vtable the class model has no class for.
pub(super) struct Extra {
    /// The class, as an imported typeinfo or the table's symbol names it.
    pub class: String,
    pub table: Vtable,
    /// Zeros before the table may be slots of it.
    pub open: bool,
}

/// What the model does not hold.
#[derive(Default)]
pub(super) struct Rest {
    /// Tables whose typeinfo is another module's or was not read, and
    /// construction tables of a base that lies before their object.
    pub extra: Vec<Extra>,
    /// Words before and after a typeinfo pointer that may be a header, of
    /// tables that were not taken.
    pub rejected: BTreeSet<u64>,
}

/// Classes and vtables of the image, into `model`, and the other tables
/// with a typeinfo pointer.
pub(super) fn read(
    image: &Image,
    data: &Data,
    symbols: &Symbols,
    groups: &Groups,
    model: &mut ClassModel,
) -> Rest {
    let mut rest = Rest::default();
    let found = typeinfos(data, symbols);
    if found.is_empty() {
        return rest;
    }
    model.abi = Abi::Itanium;
    let arm64 = image.info.architecture == "aarch64";
    // Classes.
    let mut class_at: HashMap<u64, usize> = HashMap::new();
    let mut extents: Vec<(u64, u64)> = Vec::new();
    let mut base_counts: HashMap<u64, usize> = HashMap::new();
    for (&address, &kind) in &found {
        if model.classes.len() >= MAX_CLASSES {
            model.reason(format!("more than {MAX_CLASSES} classes"));
            break;
        }
        // A type_info address comes from the file (a binding or a fixup).
        // Its fields and extent are read up to `24 + 16 * MAX_BASES` bytes
        // past it, so one too close to the top of the address space is
        // left out and the model marked partial.
        if address.checked_add(24 + 16 * MAX_BASES as u64).is_none() {
            model.reason(
                "a type_info address too close to the end of the address space was skipped",
            );
            continue;
        }
        let Some(mut name_at) = data.pointer(address + 8) else {
            continue;
        };
        if arm64 {
            // Apple's non-unique RTTI flag in the top bit.
            name_at &= !(1 << 63);
        }
        let Some(raw) = data.c_string(image, name_at) else {
            if data.name_too_long(image, name_at) {
                model.reason(LONG_NAME);
            }
            continue;
        };
        if raw.is_empty() {
            continue;
        }
        let (name, demangled) = type_name(&raw);
        let count = if kind == "vmi_class" {
            data.u32(address + 20).unwrap_or(0) as usize
        } else {
            0
        };
        base_counts.insert(address, count);
        let size = match kind {
            "class" => 16,
            "si_class" => 24,
            _ => 24 + 16 * count.min(MAX_BASES) as u64,
        };
        extents.push((address, address + size));
        class_at.insert(address, model.classes.len());
        model.classes.push(Class {
            name,
            raw_name: Some(raw),
            demangled,
            source: Source::ItaniumRtti,
            type_info: Some(address),
            kind: Some(kind),
            hierarchy: None,
            bases: Vec::new(),
            bases_partial: false,
            vtables: Vec::new(),
            derived: Vec::new(),
            constructors: Vec::new(),
            destructors: Vec::new(),
            methods: Vec::new(),
        });
    }
    // Bases.
    let names: Vec<String> = model.classes.iter().map(|c| c.name.clone()).collect();
    let resolve = |reference: BaseRef| match reference {
        BaseRef::Local(address) => class_at
            .get(&address)
            .map(|&index| (names[index].clone(), Some(index)))
            .or(Some((format!("typeinfo_{address:x}"), None))),
        BaseRef::Imported(name) => Some((name, None)),
    };
    for (&address, &index) in &class_at {
        let kind = model.classes[index].kind;
        match kind {
            Some("si_class") => match base_ref(data, address + 16).and_then(resolve) {
                Some((name, class)) => model.classes[index].bases.push(Base {
                    name,
                    class,
                    offset: 0,
                    virtual_base: false,
                    public: true,
                    direct: true,
                    evidence: address + 16,
                }),
                None => model.classes[index].bases_partial = true,
            },
            Some("vmi_class") => {
                let count = base_counts.get(&address).copied().unwrap_or(0);
                if count > MAX_BASES {
                    model.classes[index].bases_partial = true;
                }
                for base in 0..count.min(MAX_BASES) as u64 {
                    let entry = address + 24 + 16 * base;
                    let (Some((name, class)), Some(flags)) = (
                        base_ref(data, entry).and_then(resolve),
                        data.raw64(entry + 8),
                    ) else {
                        model.classes[index].bases_partial = true;
                        continue;
                    };
                    let flags = flags as i64;
                    model.classes[index].bases.push(Base {
                        name,
                        class,
                        offset: flags >> 8,
                        virtual_base: flags & 1 != 0,
                        public: flags & 2 != 0,
                        direct: true,
                        evidence: entry,
                    });
                }
            }
            _ => {}
        }
    }
    // Vtables.
    extents.sort_unstable();
    let inside_typeinfo = |word: u64| {
        let position = extents.partition_point(|&(start, _)| start <= word);
        position > 0 && word < extents[position - 1].1
    };
    let elf = image.info.format == "elf";
    let mut headers: Vec<(u64, usize, i64)> = Vec::new();
    // The tables of a base before the object that is built.
    let mut before: Vec<(u64, String, i64)> = Vec::new();
    for word in data.words() {
        let Some(value) = data.pointer(word) else {
            continue;
        };
        let Some(&class) = class_at.get(&value) else {
            continue;
        };
        if inside_typeinfo(word) || word < 8 || data.relocated(word - 8) {
            continue;
        }
        let Some(offset_to_top) = data.raw64(word - 8).map(|raw| raw as i64) else {
            continue;
        };
        if offset_to_top > 0 || offset_to_top <= -MAX_OFFSET_TO_TOP || offset_to_top % 4 != 0 {
            if elf && offset_to_top % 8 == 0 {
                if offset_to_top < MAX_OFFSET_TO_TOP && groups.end_of(word).is_some() {
                    before.push((word, model.classes[class].name.clone(), offset_to_top));
                } else {
                    rest.rejected.insert(word);
                }
            }
            continue;
        }
        headers.push((word, class, offset_to_top));
    }
    let mut foreign = foreign_headers(
        image,
        data,
        groups,
        &found,
        &class_at,
        &inside_typeinfo,
        &mut rest.rejected,
    );
    foreign.append(&mut before);
    // Where each table's header starts.
    let mut starts: Vec<u64> = headers
        .iter()
        .map(|&(word, _, _)| word - 8)
        .chain(foreign.iter().map(|&(word, _, _)| word - 8))
        .collect();
    starts.sort_unstable();
    let mut sections: Vec<(u64, u64)> = image
        .named_data_section_ranges()
        .into_iter()
        .map(|(_, start, end)| (start, end))
        .collect();
    sections.sort_unstable();
    let reader = Reader {
        data,
        groups,
        starts,
        sections,
        inside_typeinfo: &inside_typeinfo,
    };
    for (word, class, offset_to_top) in headers {
        if model.vtables.len() >= MAX_VTABLES {
            model.reason(format!("more than {MAX_VTABLES} vtables"));
            break;
        }
        let table = word + 8;
        let (slots, end) = reader.slots(table, || without_virtual_bases(model, class));
        // A table without one slot is kept only when the loader writes its
        // typeinfo word (a relocated pointer): the same two words also occur
        // in relocation rows and other metadata.
        if image.info.format == "elf"
            && slots.iter().all(|slot| *slot == SlotTarget::Null)
            && !data.relocated(word)
        {
            rest.rejected.insert(word);
            continue;
        }
        model.vtables.push(Vtable {
            address: table,
            class: Some(class),
            offset: -offset_to_top,
            header: Some(word),
            slots,
            end,
            source: Source::ItaniumRtti,
            stores: Vec::new(),
        });
    }
    for (word, class, offset_to_top) in foreign {
        let table = word + 8;
        let (slots, end) = reader.slots(table, || false);
        let in_group = groups.end_of(table).is_some();
        if !in_group
            && slots
                .iter()
                .find(|slot| **slot != SlotTarget::Null)
                .is_none()
        {
            rest.rejected.insert(word);
            continue;
        }
        rest.extra.push(Extra {
            class,
            open: false,
            table: Vtable {
                address: table,
                class: None,
                offset: -offset_to_top,
                header: Some(word),
                slots,
                end,
                source: Source::ItaniumRtti,
                stores: Vec::new(),
            },
        });
    }
    rest
}

/// Table headers `(typeinfo word, class, offset to top)` whose typeinfo is
/// another module's (the construction vtables of a class with virtual bases
/// that derives from a class of a library), or one of this image that was
/// not read. A typeinfo pointer after a zero word is in other data as well:
/// the word must lie in the sized symbol of a vtable group, or the image
/// must hold the address of the table (as a virtual table table does).
fn foreign_headers(
    image: &Image,
    data: &Data,
    groups: &Groups,
    found: &BTreeMap<u64, &'static str>,
    class_at: &HashMap<u64, usize>,
    inside_typeinfo: &dyn Fn(u64) -> bool,
    rejected: &mut BTreeSet<u64>,
) -> Vec<(u64, String, i64)> {
    if image.info.format != "elf" {
        return Vec::new();
    }
    let mut words: Vec<(u64, String)> = data
        .bound
        .iter()
        .filter(|(word, name)| !data.defined.contains_key(word) && name.starts_with("_ZTI"))
        .filter_map(|(&word, name)| Some((word, typeinfo_symbol_name(name)?)))
        .collect();
    // An image at a fixed address refers to its own copy of the typeinfo.
    let copies: HashMap<u64, String> = super::elf_symbol_relocations_of(image, &[5], &[])
        .map(|(copied, ..)| copied)
        .unwrap_or_default()
        .into_iter()
        .filter(|(at, name)| name.starts_with("_ZTI") && !class_at.contains_key(at))
        .collect();
    if !copies.is_empty() {
        for word in data.words() {
            if let Some(name) = data.pointer(word).and_then(|value| copies.get(&value))
                && let Some(class) = typeinfo_symbol_name(name)
            {
                words.push((word, class));
            }
        }
    }
    if found.keys().any(|address| !class_at.contains_key(address)) {
        for word in data.words() {
            if let Some(value) = data.pointer(word)
                && found.contains_key(&value)
                && !class_at.contains_key(&value)
            {
                words.push((word, format!("typeinfo_{value:x}")));
            }
        }
    }
    let mut headers: Vec<(u64, String, i64)> = words
        .into_iter()
        .filter(|(word, _)| {
            word % 8 == 0 && *word >= 8 && !inside_typeinfo(*word) && !data.relocated(word - 8)
        })
        .filter_map(|(word, class)| {
            let offset = data.raw64(word - 8)? as i64;
            let limit = if groups.end_of(word).is_some() {
                MAX_OFFSET_TO_TOP
            } else {
                1
            };
            if offset < limit && offset > -MAX_OFFSET_TO_TOP && offset % 4 == 0 {
                return Some((word, class, offset));
            }
            if offset % 8 == 0 {
                rejected.insert(word);
            }
            None
        })
        .collect();
    headers.sort_unstable();
    headers.dedup_by_key(|&mut (word, ..)| word);
    let mut wanted: HashSet<u64> = headers
        .iter()
        .map(|&(word, ..)| word + 8)
        .filter(|&table| groups.end_of(table).is_none())
        .collect();
    if !wanted.is_empty() {
        let mut held = HashSet::new();
        held.extend(
            data.relative
                .values()
                .filter(|value| wanted.contains(value)),
        );
        if data.loader.is_none() {
            held.extend(
                data.words()
                    .filter_map(|word| data.pointer(word))
                    .filter(|value| wanted.contains(value)),
            );
        }
        wanted = held;
    }
    headers.retain(|&(word, ..)| {
        let taken = groups.end_of(word + 8).is_some() || wanted.contains(&(word + 8));
        if !taken {
            rejected.insert(word);
        }
        taken
    });
    headers
}

/// Whether no class `class` derives from, directly or not, is a virtual
/// base: its tables then hold no offsets but the one to the top.
fn without_virtual_bases(model: &ClassModel, class: usize) -> bool {
    let mut seen = HashSet::from([class]);
    let mut work = vec![class];
    while let Some(next) = work.pop() {
        if model.classes[next].bases_partial {
            return false;
        }
        for base in &model.classes[next].bases {
            let Some(index) = base.class else {
                return false;
            };
            if base.virtual_base {
                return false;
            }
            if seen.insert(index) {
                work.push(index);
            }
        }
    }
    true
}

/// Reads the slots of tables.
struct Reader<'a> {
    data: &'a Data,
    groups: &'a Groups,
    /// Where the header of each table (its offset to the top) lies,
    /// ascending.
    starts: Vec<u64>,
    /// The sections of the image's data, ascending.
    sections: Vec<(u64, u64)>,
    inside_typeinfo: &'a dyn Fn(u64) -> bool,
}

/// The function a word holds. In a table's sized group (`grouped`) every
/// word that is bound to a symbol and is no typeinfo is a slot; elsewhere
/// the symbol must be a function by its name, as static data is bound the
/// same way.
fn slot_word(data: &Data, at: u64, grouped: bool) -> Option<SlotTarget> {
    if let Some(value) = data.pointer(at) {
        return data.is_code(value).then_some(SlotTarget::Code(value));
    }
    let name = data.bound(at)?;
    let bare = name.split('@').next().unwrap_or(name);
    let function = pure_routine(bare)
        || ["_ZTh", "_ZTv", "_ZTc"]
            .iter()
            .any(|thunk| bare.starts_with(thunk))
        || (!bare.starts_with("_ZT")
            && (grouped
                || (bare.starts_with("_Z")
                    && demangle::itanium_symbol(bare).is_some_and(|symbol| {
                        symbol.special.is_none() && symbol.text.contains('(')
                    }))));
    function.then(|| SlotTarget::Import(name.to_owned()))
}

/// The run of zero words the loader does not write, from `at` to `stop`:
/// at most `limit`.
fn zeros(data: &Data, at: u64, stop: u64, limit: usize) -> usize {
    (0..limit as u64)
        .map(|word| at + 8 * word)
        .take_while(|&at| at < stop && data.raw64(at) == Some(0) && !data.relocated(at))
        .count()
}

impl Reader<'_> {
    /// The slots of the table at `table`, and why they end
    /// ([`Vtable::end`]). `no_offsets` says whether the class has no virtual
    /// base, so that no other offsets precede the next table's header.
    fn slots(&self, table: u64, no_offsets: impl Fn() -> bool) -> (Vec<SlotTarget>, &'static str) {
        let group_end = self.groups.end_of(table);
        let next = self
            .starts
            .get(self.starts.partition_point(|&start| start < table))
            .copied();
        let section = self.sections.partition_point(|&(start, _)| start <= table);
        let section_end = section
            .checked_sub(1)
            .map(|at| self.sections[at].1)
            .filter(|&end| table < end)
            .unwrap_or(u64::MAX);
        let stop = next.unwrap_or(u64::MAX).min(group_end.unwrap_or(u64::MAX));
        let at_next = next == Some(stop);
        let slot_at = |at: u64| {
            // A typeinfo object (its first word is bound too) ends a table.
            if (self.inside_typeinfo)(at) {
                return None;
            }
            slot_word(self.data, at, group_end.is_some())
        };
        let mut slots = Vec::new();
        loop {
            let at = table + 8 * slots.len() as u64;
            if at >= stop {
                return (slots, if at_next { "next_table" } else { "symbol_end" });
            }
            // The next section is other data (the lists of functions the
            // loader calls).
            if at >= section_end {
                return (slots, "non_code_word");
            }
            if let Some(target) = slot_at(at) {
                if slots.len() == MAX_SLOTS {
                    return (slots, "slot_bound");
                }
                slots.push(target);
                continue;
            }
            if self.data.raw64(at).is_none() {
                return (slots, "unreadable");
            }
            let run = zeros(self.data, at, stop, MAX_SLOTS + 1);
            let after = at + 8 * run as u64;
            // The destructors of an abstract class, which g++ writes as two
            // zeros: slots where the table's symbol holds a slot after them,
            // or must end right after them. Without a symbol they can as
            // well be the header of a table without type information.
            let follows = after < stop && slot_at(after).is_some();
            let last = after == stop && (!at_next || no_offsets());
            if run > 0 && slots.len() + run <= MAX_SLOTS && group_end.is_some() && (follows || last)
            {
                slots.extend(std::iter::repeat_n(SlotTarget::Null, run));
                continue;
            }
            return (
                slots,
                match group_end {
                    // Offsets of the next table may be zero too, and other
                    // data after a table without a sized symbol.
                    _ if run >= 1 => "zero_words",
                    Some(_) if at_next => "next_table",
                    _ if self
                        .data
                        .bound(at)
                        .is_some_and(|name| !name.starts_with("_ZT"))
                        && !(self.inside_typeinfo)(at) =>
                    {
                        "bound_word"
                    }
                    _ => "non_code_word",
                },
            );
        }
    }
}

/// The tables of the groups that hold no typeinfo pointer, by their sized
/// symbols (`-fno-rtti`), and the start of each group that was not
/// understood. `known` has the address points of the other tables, and
/// `referenced` says whether code or data holds an address.
///
/// The header of a table is its offset to the top and a zero for the
/// typeinfo; offsets of virtual bases may precede it. The first table's
/// offset to the top is zero. A later one's is not: each table of a group is
/// that of another place in the object.
///
/// Zeros before the first slot can be offsets of virtual bases, the header,
/// or slots (the destructors of an abstract class). Where the addresses in
/// use do not say which, the table is listed from its first certain slot.
pub(super) fn symbol_tables(
    data: &Data,
    groups: &[(u64, u64, String)],
    known: &BTreeSet<u64>,
    referenced: &dyn Fn(u64) -> bool,
) -> (Vec<Extra>, BTreeSet<u64>) {
    enum Word {
        Slot(SlotTarget),
        Number(i64),
    }
    /// A table: its address point, the offset to the top, where the numbers
    /// before its header begin, and whether slots may precede it.
    struct Point {
        at: usize,
        offset: i64,
        numbers: usize,
        open: bool,
    }
    let mut tables = Vec::new();
    let mut unread = BTreeSet::new();
    let mut done = HashSet::new();
    for (start, size, name) in groups {
        let end = start.saturating_add(*size);
        if start % 8 != 0 || known.range(start..=&end).next().is_some() || !done.insert(*start) {
            continue;
        }
        // The bytes of another module's table, which the loader copies, are
        // not in the image.
        if data.raw64(*start).is_none() {
            continue;
        }
        let mut words = Vec::new();
        let mut at = *start;
        while at < end && words.len() <= 2 * MAX_SLOTS {
            match (slot_word(data, at, true), data.raw64(at)) {
                (Some(slot), _) => words.push(Word::Slot(slot)),
                (None, Some(raw)) if !data.relocated(at) => words.push(Word::Number(raw as i64)),
                _ => break,
            }
            at += 8;
        }
        if at < end {
            unread.insert(*start);
            continue;
        }
        let zero = |at: usize| matches!(words[at], Word::Number(0));
        let slot = |at: usize| matches!(words[at], Word::Slot(_));
        let next_slot = |from: usize| (from..words.len()).find(|&at| slot(at));
        let Some(first) = next_slot(0) else {
            // Without a function: a class with virtual bases has just the
            // header after their offsets. More zeros may be slots.
            if (0..words.len()).filter(|&at| zero(at)).count() > 2 {
                unread.insert(*start);
            }
            continue;
        };
        let run = (0..first).rev().take_while(|&at| zero(at)).count();
        // The word before the zeros is the offset to the top of a second
        // table if the first one's header can be before it.
        let second = (first - run).checked_sub(1).filter(|&number| {
            (1..number).any(|at| zero(at) && zero(at - 1))
                && matches!(words[number], Word::Number(offset) if offset % 8 == 0)
        });
        let mut candidates: Vec<usize> = (first - run + 2..=first).collect();
        candidates.extend(second.map(|number| number + 2).filter(|&at| at <= first));
        let used: Vec<usize> = candidates
            .iter()
            .copied()
            .filter(|&at| referenced(start + 8 * at as u64))
            .collect();
        let point = match (&*candidates, &*used) {
            ([], _) => None,
            (_, &[at]) | (&[at], _) => Some((at, false)),
            _ if second.is_some() => None,
            _ => Some((first, true)),
        };
        let Some((at, open)) = point else {
            unread.insert(*start);
            continue;
        };
        let mut offset = 0;
        if let Some(number) = second
            && at == number + 2
            && let Word::Number(second) = words[number]
        {
            offset = second;
            unread.insert(*start);
        }
        let mut points = vec![Point {
            at,
            offset,
            numbers: 0,
            open,
        }];
        let mut understood = true;
        let mut at = first;
        while at < words.len() {
            if slot(at) {
                at += 1;
                continue;
            }
            let Some(next) = next_slot(at) else {
                break;
            };
            let header = (at..next).rev().find(|&word| !zero(word));
            if let Some(header) = header
                && let Word::Number(offset) = words[header]
            {
                if next - header < 2 || offset.abs() >= MAX_OFFSET_TO_TOP || offset % 4 != 0 {
                    understood = false;
                    break;
                }
                points.push(Point {
                    at: header + 2,
                    offset,
                    numbers: at,
                    open: false,
                });
            }
            at = next;
        }
        if !understood {
            unread.insert(*start);
        }
        let class = demangle::itanium_symbol(name)
            .map_or_else(|| name[4..].to_owned(), |symbol| symbol.qualified);
        for (position, point) in points.iter().enumerate() {
            // Zeros among the numbers before the next header, or in those of
            // a last table without a function, may be slots. Only zeros up
            // to the end of the group are.
            let (stop, mut why) = match points.get(position + 1) {
                Some(next) if (next.numbers..next.at - 2).any(zero) => (next.numbers, "zero_words"),
                Some(next) => (next.numbers, "next_table"),
                None if (at..words.len()).all(zero) => (words.len(), "symbol_end"),
                None => (at, "zero_words"),
            };
            let mut slots: Vec<SlotTarget> = words[point.at..stop]
                .iter()
                .map(|word| match word {
                    Word::Slot(target) => target.clone(),
                    Word::Number(_) => SlotTarget::Null,
                })
                .collect();
            if slots.len() > MAX_SLOTS {
                slots.truncate(MAX_SLOTS);
                why = "slot_bound";
            }
            tables.push(Extra {
                class: class.clone(),
                open: point.open,
                table: Vtable {
                    address: start + 8 * point.at as u64,
                    class: None,
                    offset: -point.offset,
                    header: None,
                    slots,
                    end: why,
                    source: Source::Symbol,
                    stores: Vec::new(),
                },
            });
        }
    }
    (tables, unread)
}

/// The groups with a word the loader writes, or a pointer, that is in none
/// of the tables read. `covered` says whether a word is.
pub(super) fn unlisted_groups(
    data: &Data,
    groups: &Groups,
    covered: &dyn Fn(u64) -> bool,
) -> BTreeSet<u64> {
    groups
        .rows
        .iter()
        .filter(|&&(start, size, _)| {
            // One too long to be looked through may hold more.
            size > 32 * MAX_SLOTS as u64
                || (start.next_multiple_of(8)..start.saturating_add(size))
                    .step_by(8)
                    .take(4 * MAX_SLOTS)
                    .any(|word| {
                        !covered(word)
                            && (data.relocated(word)
                                || slot_word(data, word, true).is_some()
                                || data
                                    .pointer(word)
                                    .is_some_and(|value| value != 0 && data.contains(value)))
                    })
        })
        .map(|&(start, ..)| start)
        .collect()
}

/// Members, constructors and destructors named by the image's function
/// symbols (Itanium `_Z` and MSVC `?` names).
pub(super) fn symbol_members(symbols: &Symbols, model: &mut ClassModel) {
    if model.classes.is_empty() {
        return;
    }
    let mut seen: std::collections::HashMap<(usize, Member), std::collections::HashSet<u64>> =
        std::collections::HashMap::new();
    // A name several classes have (two units' classes of an anonymous
    // namespace mangle alike) does not say which of them a member is.
    let mut named: std::collections::HashMap<&str, usize> = std::collections::HashMap::new();
    for class in &model.classes {
        *named.entry(class.name.as_str()).or_default() += 1;
    }
    let shared: std::collections::HashSet<usize> = model
        .classes
        .iter()
        .enumerate()
        .filter(|(_, class)| named[class.name.as_str()] > 1)
        .map(|(index, _)| index)
        .collect();
    for (address, raw) in &symbols.functions {
        let (scope, text, structor) = if raw.starts_with("_Z") {
            let Some(symbol) = demangle::itanium_symbol(raw) else {
                continue;
            };
            if symbol.special.is_some() {
                continue;
            }
            let Some(scope) = symbol.scope.clone() else {
                continue;
            };
            (scope, symbol.text, symbol.structor)
        } else if raw.starts_with('?') {
            let Some(name) = crate::demangle_msvc::qualified_name(raw) else {
                continue;
            };
            let Some((scope, last)) = name.rsplit_once("::") else {
                continue;
            };
            let structor = if raw.starts_with("??0") {
                Some(demangle::Structor::Constructor(1))
            } else if raw.starts_with("??1") || last.starts_with('~') {
                Some(demangle::Structor::Destructor(1))
            } else {
                None
            };
            (scope.to_owned(), name.clone(), structor)
        } else {
            continue;
        };
        let Some(index) = model.class(&scope) else {
            continue;
        };
        if shared.contains(&index) {
            continue;
        }
        let class = &mut model.classes[index];
        let kind = match structor {
            Some(demangle::Structor::Constructor(_)) => Member::Constructor,
            Some(demangle::Structor::Destructor(_)) => Member::Destructor,
            None if class.methods.len() >= 4096 => continue,
            None => Member::Method,
        };
        // The addresses each list holds, seeded from the list on first use:
        // searching the list per symbol was quadratic for a class that many
        // symbols name (P2-M16).
        let known = seen.entry((index, kind)).or_insert_with(|| match kind {
            Member::Constructor => class.constructors.iter().map(|(at, _)| *at).collect(),
            Member::Destructor => class.destructors.iter().map(|(at, _)| *at).collect(),
            Member::Method => class.methods.iter().map(|(at, _)| *at).collect(),
        });
        #[cfg(test)]
        super::scan_work(1);
        if !known.insert(*address) {
            continue;
        }
        match kind {
            Member::Constructor => class.constructors.push((*address, Source::Symbol)),
            Member::Destructor => class.destructors.push((*address, Source::Symbol)),
            Member::Method => class.methods.push((*address, text)),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Member {
    Constructor,
    Destructor,
    Method,
}

#[cfg(test)]
mod fuzz_regressions {
    use std::{collections::HashMap, path::Path};

    use crate::classes::{Abi, ClassModel, Data, Groups, Symbols};
    use crate::image::Image;

    #[test]
    fn a_type_info_at_the_top_of_the_address_space_is_skipped() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/classes/hier-gcc-O2");
        let image = Image::open(&path).unwrap();
        let mut data = Data::read(&image, None);
        data.bound.clear();
        data.bound.insert(u64::MAX - 7, super::CLASS.to_owned());
        let symbols = Symbols {
            data: HashMap::new(),
            imports: HashMap::new(),
            functions: Vec::new(),
            starts: Default::default(),
        };
        let mut model = ClassModel::empty(&image);

        super::read(&image, &data, &symbols, &Groups::read(&image), &mut model);

        assert_eq!(model.abi, Abi::Itanium);
        assert!(model.classes.is_empty());
        assert!(
            model
                .partial_reasons
                .iter()
                .any(|reason| reason.contains("too close to the end of the address space")),
            "{:?}",
            model.partial_reasons
        );
    }
}
