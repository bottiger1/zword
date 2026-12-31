//! C++ class recovery (batch 10b, track `cpp`).
//!
//! What the image states about its C++ classes is read as observed
//! metadata:
//!
//! - MSVC RTTI in PE x86-64 images ([`msvc`]): complete object locators,
//!   type descriptors with decorated names, class hierarchy descriptors and
//!   base class arrays; a vftable is the table after a pointer to a locator.
//! - Itanium C++ ABI RTTI in ELF, Mach-O and MinGW PE images
//!   ([`itanium`]): `typeinfo` objects (`__class_type_info`,
//!   `__si_class_type_info`, `__vmi_class_type_info`) found from the
//!   relocations, binds or MinGW pseudo-relocations that bind their first
//!   word, or from `_ZTI` symbols; vtables found from their offset-to-top
//!   and typeinfo words.
//!
//! What is inferred is marked so: where a vtable ends (the first word that
//! is not a code pointer), vtables without RTTI found from code that stores
//! a table address (`vtable_store`), constructors and destructors found
//! from those stores, `Class::slot_N` names, and the class of a virtual
//! call's object ([`virtual_calls`]).
//!
//! The model is a function of the image and its function index (and, for
//! constructors, its reference index). One process builds it once per
//! binary and keeps it ([`model_for`]); it is also kept in the store, keyed
//! by those inputs, so that a later process reads it instead of building
//! it again ([`persist`]).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    sync::{Arc, Mutex, OnceLock},
};

use crate::{
    data_refs::{Filter, Loader},
    function_index::{FunctionIndex, NameKind},
    image::Image,
    quick_refs::{QuickRefs, RefKind},
};

mod declared;
pub mod demangle;
mod evidence;
pub mod export;
pub mod fields;
mod folding;
mod itanium;
mod msvc;
pub mod persist;
pub mod present;
pub mod propagate;
pub(crate) mod sweep_time;
#[cfg(test)]
mod tests;
pub mod tools;
pub mod virtual_calls;

/// Data bytes read from the image in all.
pub const MAX_DATA_BYTES: usize = 64 * 1024 * 1024;
/// Classes kept.
pub const MAX_CLASSES: usize = 200_000;
/// Vtables kept.
pub const MAX_VTABLES: usize = 200_000;
/// Slots read per vtable.
pub const MAX_SLOTS: usize = 1024;
/// Bases read per class.
pub const MAX_BASES: usize = 64;
/// Longest type name string read.
pub const MAX_NAME_BYTES: usize = 64 * 1024;
/// Why a class whose name is longer than [`MAX_NAME_BYTES`] is left out.
const LONG_NAME: &str = "a class whose type name is longer than 65536 bytes was left out: its tables are missing or \
     have no class";
/// Size of the header at the start of a 64-bit ELF file.
const ELF_HEADER_BYTES: u64 = 64;
/// Longest symbol name read for a relocation.
const MAX_SYMBOL_NAME: usize = 64 * 1024;
/// Bytes of the names over [`SHORT_NAME`] kept for one image: many symbols
/// or type descriptors can share one long name.
const MAX_LONG_NAMES: usize = 128 * 1024 * 1024;
/// Names up to this length do not count towards [`MAX_LONG_NAMES`].
const SHORT_NAME: usize = 512;
/// The name of a symbol that a relocation binds and that could not be read.
pub(crate) const UNREAD_NAME: &str = "<symbol name not read>";
/// Relocations of an ELF image read.
const MAX_RELOCATIONS: usize = 4_000_000;
/// Vtable slots listed per function in [`ClassModel::slot_functions`]: a
/// list this long may leave some out.
pub const MAX_HELD: usize = 64;
/// Code and data bytes read for the references to the functions vtables
/// hold ([`entered_elsewhere`]).
const MAX_SCAN_BYTES: u64 = 512 * 1024 * 1024;
/// PE exports read to end tables at the data they name.
const MAX_EXPORTS: usize = 65_536;
/// Sized ELF vtable symbols read for the extent of vtables.
const MAX_OBJECTS: usize = 1 << 20;
/// Symbols starting at or before a table checked for one covering it.
const MAX_COVERING: usize = 64;
/// Slots past a table's known extent kept per function for an annotated
/// size to cover; a function in more is held by no proven table.
pub(crate) const MAX_UNKNOWN_SLOTS: usize = 16;
/// Binary models one process keeps.
const MAX_CACHED_MODELS: usize = 8;
const READ_WINDOW: usize = 64 * 1024;

/// The C++ ABI whose RTTI the image holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Abi {
    Msvc,
    Itanium,
    None,
}

/// Where a class, a vtable or a name came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// MSVC RTTI structures (observed).
    MsvcRtti,
    /// Itanium RTTI structures (observed).
    ItaniumRtti,
    /// A symbol of the image (observed).
    Symbol,
    /// Code that stores the table's address into an object (inferred).
    VtableStore,
}

impl Source {
    pub fn inferred(self) -> bool {
        self == Source::VtableStore
    }
}

/// One base of a class, as its RTTI states it.
#[derive(Debug, Clone)]
pub struct Base {
    /// The base's name as shown.
    pub name: String,
    /// The base's index in [`ClassModel::classes`] when it is known.
    pub class: Option<usize>,
    /// Offset of the base subobject (MSVC `mdisp`; Itanium offset). For a
    /// virtual base: MSVC `vdisp` (the offset inside the virtual base
    /// table), Itanium the offset of the virtual base offset in the vtable
    /// (negative).
    pub offset: i64,
    pub virtual_base: bool,
    pub public: bool,
    /// A direct base (MSVC base class arrays also list indirect bases).
    pub direct: bool,
    /// The address of the RTTI structure that states it.
    pub evidence: u64,
}

/// One C++ class.
#[derive(Debug, Clone)]
pub struct Class {
    /// Demangled name, or the raw name when it is not decoded.
    pub name: String,
    /// Decorated (MSVC) or mangled (Itanium) name as read.
    pub raw_name: Option<String>,
    pub demangled: bool,
    pub source: Source,
    /// Type descriptor (MSVC) or typeinfo object (Itanium).
    pub type_info: Option<u64>,
    /// Itanium typeinfo kind: `class`, `si_class`, `vmi_class`; MSVC
    /// `single`, `multiple`, `virtual` from the hierarchy attributes.
    pub kind: Option<&'static str>,
    /// MSVC class hierarchy descriptor.
    pub hierarchy: Option<u64>,
    pub bases: Vec<Base>,
    /// Bases left unread (bounds or unreadable entries).
    pub bases_partial: bool,
    /// Indices into [`ClassModel::vtables`].
    pub vtables: Vec<usize>,
    pub derived: Vec<usize>,
    /// `(function, source)`: observed from a symbol, or inferred.
    pub constructors: Vec<(u64, Source)>,
    pub destructors: Vec<(u64, Source)>,
    /// Functions whose symbol names them as members: `(address, name)`.
    pub methods: Vec<(u64, String)>,
}

/// What a vtable slot holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SlotTarget {
    /// A code address.
    Code(u64),
    /// An import bound by the loader (`__cxa_pure_virtual`, a function of
    /// another module).
    Import(String),
    /// A zero word: GCC writes one for each of the two destructors of an
    /// abstract class.
    Null,
}

#[derive(Debug, Clone)]
pub struct Vtable {
    /// The address point: the first slot.
    pub address: u64,
    pub class: Option<usize>,
    /// Offset of the subobject this table serves (MSVC locator `offset`,
    /// Itanium `-offset_to_top`).
    pub offset: i64,
    /// MSVC complete object locator; Itanium typeinfo slot address.
    pub header: Option<u64>,
    pub slots: Vec<SlotTarget>,
    /// Why the slots end: `non_code_word`, `next_table`, `slot_bound`,
    /// `unreadable`, `zero_words` (zeros that may be slots or offsets
    /// follow), `bound_word` (the loader binds the next word to a symbol
    /// that does not say whether it is a function), or other data they ran into ([`end_tables`]):
    /// `section_end`, `symbol_end`, `next_symbol`, `referenced`.
    pub end: &'static str,
    pub source: Source,
    /// Functions that write the address point (from the reference index).
    pub stores: Vec<u64>,
}

impl Vtable {
    /// The name of the class this table belongs to.
    pub fn class_name<'a>(&self, model: &'a ClassModel) -> std::borrow::Cow<'a, str> {
        match self.class {
            Some(class) => model.classes[class].name.as_str().into(),
            None => format!("vtable_{:x}", self.address).into(),
        }
    }
}

/// Every class and vtable of one image.
#[derive(Debug, Clone)]
pub struct ClassModel {
    pub format: String,
    pub architecture: String,
    pub abi: Abi,
    pub classes: Vec<Class>,
    pub vtables: Vec<Vtable>,
    /// Function -> `(vtable, slot)` for every code slot.
    pub slot_functions: HashMap<u64, Vec<(usize, usize)>>,
    /// All of them for a function whose list above is cut short: what names
    /// the function is decided on every table.
    pub long_held: HashMap<u64, Vec<(usize, usize)>>,
    /// The functions named after a base without a table ([`Naming::Base`]):
    /// the base and the slot, found on first use.
    base_names: std::sync::OnceLock<HashMap<u64, (usize, usize)>>,
    /// Address point -> vtable.
    pub by_address: BTreeMap<u64, usize>,
    pub by_name: HashMap<String, usize>,
    pub partial_reasons: Vec<String>,
    /// The constructor layer (reference index) was applied.
    pub stores_read: bool,
    /// Classes whose RTTI was reached only as a base of another class.
    pub base_only: usize,
    /// An image format or architecture whose RTTI is not read.
    pub unsupported: Option<String>,
    /// The functions vtable slots hold that something other than a vtable
    /// slot may enter or name ([`entered_elsewhere`]): a code or data
    /// reference, or a symbol that is not a member of the class the
    /// vtables give it. `None` when the image was not read whole for them.
    pub entered_elsewhere: Option<BTreeSet<u64>>,
    /// The functions of `entered_elsewhere` that are there only because a
    /// slot holding them lies past what is observed of its table's
    /// extent, with those slots: `(table address point, slot address)`.
    /// An annotated size of the table's group may cover them
    /// ([`virtual_calls::annotated_vtable_class`]).
    pub extent_unknown: BTreeMap<u64, Vec<(u64, u64)>>,
    /// Address points of the Itanium tables whose header and address
    /// point lie inside an ELF `_ZTV` data symbol: that object is the
    /// class's vtable group, so the table is one.
    pub symbol_vtables: BTreeSet<u64>,
    /// The deleting destructors in slots, by their code ([`folding`]).
    pub deleting: BTreeSet<u64>,
    /// The routines of the runtime that stand in the slots of pure virtual
    /// functions of several classes: of no class.
    pub pure: BTreeSet<u64>,
}

/// What a function vtables hold is named after ([`ClassModel::naming`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Naming {
    /// This table's class: the only one, or the one all others derive from.
    Table(usize, usize),
    /// This class, which all holders derive from and which has no vtable in
    /// the image, and the slot.
    Base(usize, usize),
    /// The first table of several, none of which is known to be of the class
    /// the function is from.
    First(usize, usize),
}

impl ClassModel {
    fn empty(image: &Image) -> Self {
        Self {
            format: image.info.format.clone(),
            architecture: image.info.architecture.clone(),
            abi: Abi::None,
            classes: Vec::new(),
            vtables: Vec::new(),
            slot_functions: HashMap::new(),
            long_held: HashMap::new(),
            base_names: Default::default(),
            by_address: BTreeMap::new(),
            by_name: HashMap::new(),
            partial_reasons: Vec::new(),
            stores_read: false,
            base_only: 0,
            unsupported: None,
            entered_elsewhere: None,
            extent_unknown: BTreeMap::new(),
            symbol_vtables: BTreeSet::new(),
            deleting: BTreeSet::new(),
            pure: BTreeSet::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty() && self.vtables.is_empty()
    }

    pub fn partial(&self) -> bool {
        !self.partial_reasons.is_empty()
    }

    fn reason(&mut self, reason: impl Into<String>) {
        let reason = reason.into();
        if self.partial_reasons.len() < 16 && !self.partial_reasons.contains(&reason) {
            self.partial_reasons.push(reason);
        }
    }

    /// The class named `name` (demangled or raw).
    pub fn class(&self, name: &str) -> Option<usize> {
        self.by_name.get(name).copied()
    }

    /// The class of a vtable or type descriptor at `address`, or the class
    /// whose vtables contain `address`.
    pub fn class_at(&self, address: u64) -> Option<usize> {
        if let Some(class) = self
            .classes
            .iter()
            .position(|class| class.type_info == Some(address) || class.hierarchy == Some(address))
        {
            return Some(class);
        }
        let (_, &table) = self.by_address.range(..=address).next_back()?;
        let vtable = &self.vtables[table];
        let end = vtable
            .address
            .saturating_add(8 * vtable.slots.len().max(1) as u64);
        (address < end).then_some(vtable.class).flatten()
    }

    /// The vtable of class `class` that serves the subobject at `offset`.
    pub fn vtable_of(&self, class: usize, offset: i64) -> Option<&Vtable> {
        self.classes[class]
            .vtables
            .iter()
            .map(|&table| &self.vtables[table])
            .find(|table| table.offset == offset)
    }

    /// Classes derived from `class`, directly or not (bounded), in order.
    pub fn descendants(&self, class: usize, limit: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut seen = BTreeSet::new();
        let mut work = vec![class];
        while let Some(next) = work.pop() {
            for &derived in &self.classes[next].derived {
                if seen.insert(derived) {
                    if out.len() == limit {
                        return out;
                    }
                    out.push(derived);
                    work.push(derived);
                }
            }
        }
        out
    }

    /// The `Class::slot_N` name of a slot. A class with several bases has a
    /// table for each, and slot N of two of them is not one function: the
    /// table of the object's start has the plain name, a slot of another
    /// table that holds something else is `Class::slot_N_at_0x10`, after the
    /// subobject the table serves. Where that would not tell two tables apart
    /// (Itanium construction vtables, two classes of one name) the table's
    /// address does: `Class::slot_N_of_3210`.
    pub fn slot_name(&self, table: usize, slot: usize) -> String {
        let own = &self.vtables[table];
        let mut name = format!("{}::slot_{slot}", own.class_name(self));
        let Some(class) = own.class else {
            return name;
        };
        let held = own.slots.get(slot);
        let rank = |index: usize| (self.vtables[index].offset != 0, index);
        let other = |index: usize| matches!(self.vtables[index].slots.get(slot), found @ Some(SlotTarget::Code(_)) if found != held);
        let tables = &self.classes[class].vtables;
        let namesake = self
            .by_name
            .get(&self.classes[class].name)
            .is_some_and(|&named| named != class);
        if !namesake
            && !tables
                .iter()
                .any(|&index| rank(index) < rank(table) && other(index))
        {
            return name;
        }
        let shared = tables.iter().any(|&index| {
            index != table && self.vtables[index].offset == own.offset && other(index)
        });
        if own.offset > 0 && !shared && !namesake {
            name.push_str(&format!("_at_{:#x}", own.offset));
        } else {
            name.push_str(&format!("_of_{:x}", own.address));
        }
        name
    }

    /// Every table and slot that holds `function`.
    pub(crate) fn holders(&self, function: u64) -> &[(usize, usize)] {
        self.long_held
            .get(&function)
            .or_else(|| self.slot_functions.get(&function))
            .map_or(&[], Vec::as_slice)
    }

    /// The classes of the tables that hold `function`; `None` where one of the
    /// tables has no known class.
    fn holding_classes(&self, function: u64) -> Option<BTreeSet<usize>> {
        self.holders(function)
            .iter()
            .map(|&(table, _)| self.vtables[table].class)
            .collect()
    }

    /// What names `function`: of the classes whose tables hold it the one all
    /// others derive from, which they have it from; else the nearest base of
    /// all of them, where that has no table. Nothing where it is the runtime's
    /// routine for pure virtual functions.
    pub(crate) fn naming(&self, function: u64) -> Option<Naming> {
        if self.pure.contains(&function) {
            return None;
        }
        let held = self.holders(function);
        let &(table, slot) = held.first()?;
        let Some(classes) = self.holding_classes(function) else {
            // One table without a class is all there is to name it after.
            return Some(if held.iter().all(|&(other, _)| other == table) {
                Naming::Table(table, slot)
            } else {
                Naming::First(table, slot)
            });
        };
        if classes.len() < 2 {
            return Some(Naming::Table(table, slot));
        }
        if let Some((table, slot)) = self.common_holder(held, &classes) {
            return Some(Naming::Table(table, slot));
        }
        let bases = self.base_names.get_or_init(|| self.find_base_names());
        Some(match bases.get(&function) {
            Some(&(class, slot)) => Naming::Base(class, slot),
            None => Naming::First(table, slot),
        })
    }

    /// The table of `held` whose class all others of `classes` derive from.
    fn common_holder(
        &self,
        held: &[(usize, usize)],
        classes: &BTreeSet<usize>,
    ) -> Option<(usize, usize)> {
        let mut common = classes.clone();
        for &class in classes {
            let bases = export::with_bases(self, class);
            common.retain(|base| bases.contains(base));
            if common.is_empty() {
                return None;
            }
        }
        (held.iter().copied())
            .filter(|&(table, _)| {
                self.vtables[table]
                    .class
                    .is_some_and(|class| common.contains(&class))
            })
            .min_by_key(|&(table, _)| (self.vtables[table].offset != 0, table))
    }

    /// The functions that several classes hold in one slot which have a base
    /// without a table in common, none of them being a base of the others.
    /// Two functions in the same slot of one such base are left out: at most
    /// one of them is from it. So is one in a slot that a class derived from
    /// the base does not have, or has as a pure one.
    ///
    /// Overrides of equal code of which a compiler or a linker kept one look
    /// like one function of the base: the line that comes with the name says so.
    fn find_base_names(&self) -> HashMap<u64, (usize, usize)> {
        let mut found: BTreeMap<(usize, usize), Vec<u64>> = BTreeMap::new();
        for &function in self.slot_functions.keys() {
            if let Some(place) = self.base_without_table(function) {
                found.entry(place).or_default().push(function);
            }
        }
        let bases: BTreeSet<usize> = found.keys().map(|&(base, _)| base).collect();
        for table in self.vtables.iter().filter(|table| table.offset == 0) {
            let Some(class) = table.class else { continue };
            for base in propagate::at_zero(self, class) {
                if bases.contains(&base) {
                    let absent: Vec<_> = found
                        .range((base, 0)..=(base, usize::MAX))
                        .map(|(&place, _)| place)
                        .filter(|&(_, slot)| match table.slots.get(slot) {
                            None => true,
                            Some(SlotTarget::Import(name)) => name.contains("pure_virtual"),
                            Some(SlotTarget::Code(function)) => self.pure.contains(function),
                            Some(_) => false,
                        })
                        .collect();
                    for place in absent {
                        found.remove(&place);
                    }
                }
            }
        }
        (found.into_iter())
            .filter_map(|(place, functions)| match functions[..] {
                [function] => Some((function, place)),
                _ => None,
            })
            .collect()
    }

    fn base_without_table(&self, function: u64) -> Option<(usize, usize)> {
        let held = self.holders(function);
        let &(_, slot) = held.first()?;
        let classes = self.holding_classes(function)?;
        if classes.len() < 2
            || held.iter().any(|&(_, other)| other != slot)
            || (held.iter()).any(|&(table, slot)| folding::destructor(self, table, slot))
            || classes
                .iter()
                .any(|&class| self.classes[class].bases_partial)
            || self.common_holder(held, &classes).is_some()
        {
            return None;
        }
        let known: BTreeSet<(usize, i64)> = held
            .iter()
            .map(|&(table, _)| {
                (
                    self.vtables[table].class.unwrap(),
                    self.vtables[table].offset,
                )
            })
            .collect();
        let (base, 0) = propagate::common_class(self, &known)? else {
            return None;
        };
        let nameless = |class: usize| {
            self.classes[class].vtables.is_empty()
                && self.by_name.get(&self.classes[class].name) == Some(&class)
        };
        if !nameless(base) {
            return None;
        }
        // Another common base without a table may be the one that places the
        // subobject, and have a function of its own there.
        if known.iter().any(|&(_, offset)| offset != 0) {
            let mut common: Option<BTreeSet<usize>> = None;
            for &class in &classes {
                let mut bases = export::with_bases(self, class);
                if let Some(common) = common {
                    bases.retain(|class| common.contains(class));
                }
                common = Some(bases);
            }
            let inside = propagate::at_zero(self, base);
            if (common?.into_iter())
                .any(|class| !inside.contains(&class) && self.classes[class].vtables.is_empty())
            {
                return None;
            }
        }
        Some((base, slot))
    }

    /// The `Class::slot_N` name of `function`, from what [`Self::naming`] says.
    pub(crate) fn function_name(&self, function: u64) -> Option<String> {
        Some(match self.naming(function)? {
            Naming::Table(table, slot) | Naming::First(table, slot) => self.slot_name(table, slot),
            Naming::Base(class, slot) => format!("{}::slot_{slot}", self.classes[class].name),
        })
    }

    fn finish(&mut self) {
        self.classes.truncate(MAX_CLASSES);
        self.vtables.truncate(MAX_VTABLES);
        // Link bases to classes by name, then derived lists.
        let names: HashMap<String, usize> = self
            .classes
            .iter()
            .enumerate()
            .map(|(index, class)| (class.name.clone(), index))
            .collect();
        for class in &mut self.classes {
            for base in &mut class.bases {
                if base.class.is_none() {
                    base.class = names.get(&base.name).copied();
                }
            }
        }
        // A set of the links already made: with many classes sharing one
        // base, searching its derived list per class was quadratic (P2-M16).
        let mut linked: HashSet<(usize, usize)> = self
            .classes
            .iter()
            .enumerate()
            .flat_map(|(base, class)| class.derived.iter().map(move |&derived| (base, derived)))
            .collect();
        for index in 0..self.classes.len() {
            let direct: Vec<usize> = self.classes[index]
                .bases
                .iter()
                .filter(|base| base.direct)
                .filter_map(|base| base.class)
                .filter(|&base| base != index)
                .collect();
            for base in direct {
                #[cfg(test)]
                scan_work(1);
                if linked.insert((base, index)) {
                    self.classes[base].derived.push(index);
                }
            }
        }
        for class in &mut self.classes {
            class.vtables.clear();
        }
        self.vtables.sort_by_key(|table| table.address);
        self.vtables.dedup_by_key(|table| table.address);
        self.by_address.clear();
        self.slot_functions.clear();
        self.long_held.clear();
        self.base_names = Default::default();
        for (index, table) in self.vtables.iter().enumerate() {
            self.by_address.insert(table.address, index);
            if let Some(class) = table.class {
                self.classes[class].vtables.push(index);
            }
            for (slot, target) in table.slots.iter().enumerate() {
                if let SlotTarget::Code(function) = target {
                    let held = self.slot_functions.entry(*function).or_default();
                    if held.len() < MAX_HELD {
                        held.push((index, slot));
                    } else {
                        self.long_held
                            .entry(*function)
                            .or_insert_with(|| held.clone())
                            .push((index, slot));
                    }
                }
            }
        }
        self.by_name = names;
        for class in &self.classes {
            if let Some(raw) = &class.raw_name {
                let index = self.by_name[&class.name];
                self.by_name.entry(raw.clone()).or_insert(index);
            }
        }
    }
}

#[cfg(test)]
thread_local! {
    /// List entries compared, or set probes made, while linking classes on
    /// this thread.
    pub(crate) static SCAN_WORK: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

#[cfg(test)]
pub(crate) fn scan_work(steps: usize) {
    SCAN_WORK.with(|work| work.set(work.get() + steps as u64));
}

/// The image's data, with pointer values as the loader would write them.
pub(crate) struct Data {
    blocks: Vec<(u64, Vec<u8>)>,
    /// ELF RELATIVE relocations: slot -> addend.
    relative: HashMap<u64, u64>,
    /// Slots the loader binds to a named symbol (of another module, or
    /// exported by this one).
    bound: HashMap<u64, String>,
    /// Bound slots whose symbol this image defines: the value written.
    defined: HashMap<u64, u64>,
    fixups: Option<Arc<crate::macho_fixups::FixupTable>>,
    /// Executable ranges, ascending and merged.
    code: Vec<(u64, u64)>,
    /// The image's relocations, where they say which words are addresses:
    /// an image the loader may move, whose relocations are read in full.
    loader: Option<Loader>,
    /// What is left of [`MAX_LONG_NAMES`] for type names.
    long_names: std::cell::Cell<usize>,
    pub complete: bool,
}

impl Data {
    fn read(image: &Image, loader: Option<Loader>) -> Self {
        let mut code: Vec<(u64, u64)> = image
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
        code.sort_unstable();
        // A linked ELF file whose first segment also holds the code (gold,
        // `-z noseparate-code`) starts with its header: no function is at
        // address 0, and a zero word is no slot.
        if image.info.format == "elf" && !image.laid_out_object() {
            for (start, end) in &mut code {
                if *start == 0 {
                    *start = ELF_HEADER_BYTES.min(*end);
                }
            }
        }
        let mut merged: Vec<(u64, u64)> = Vec::with_capacity(code.len());
        for (start, end) in code {
            match merged.last_mut() {
                Some(last) if start <= last.1 => last.1 = last.1.max(end),
                _ => merged.push((start, end)),
            }
        }
        let mut data = Data {
            blocks: Vec::new(),
            relative: HashMap::new(),
            bound: HashMap::new(),
            defined: HashMap::new(),
            fixups: None,
            code: merged,
            loader: loader.filter(|loader| {
                image.info.architecture == "x86_64"
                    && loader.filter == Filter::Required
                    && matches!(loader.model, "elf_dynamic" | "pe_base_relocations")
            }),
            long_names: std::cell::Cell::new(MAX_LONG_NAMES),
            complete: true,
        };
        let mut read = 0usize;
        for (index, segment) in image.info.segments.iter().enumerate() {
            if !segment.readable
                || segment.executable
                || matches!(
                    segment.name.as_deref(),
                    Some(".rsrc" | ".reloc" | ".pdata" | ".xdata" | ".eh_frame")
                )
                || segment
                    .name
                    .as_deref()
                    .is_some_and(|name| name.starts_with(".debug"))
            {
                continue;
            }
            let backed = segment.file_size.min(segment.memory_size);
            let mut bytes = Vec::new();
            let mut delta = 0u64;
            while delta < backed {
                if read >= MAX_DATA_BYTES {
                    data.complete = false;
                    break;
                }
                let Ok(chunk) = image.read_data_chunk(index, delta, READ_WINDOW) else {
                    break;
                };
                if chunk.is_empty() {
                    break;
                }
                read += chunk.len();
                delta += chunk.len() as u64;
                bytes.extend_from_slice(&chunk);
            }
            if bytes.is_empty() {
                continue;
            }
            // A segment address is a header field. Every reader of a block
            // computes `start + len` and rounds `start` up to a word, so a
            // block that reaches the top of the address space is left out
            // here rather than checked at each use.
            if segment
                .address
                .checked_add(bytes.len() as u64)
                .and_then(|end| end.checked_add(8))
                .is_none()
            {
                data.complete = false;
                continue;
            }
            data.blocks.push((segment.address, bytes));
        }
        data.blocks.sort_by_key(|(address, _)| *address);
        // Overlapping blocks (sections inside segments) keep the first.
        let mut kept: Vec<(u64, Vec<u8>)> = Vec::with_capacity(data.blocks.len());
        for (start, bytes) in std::mem::take(&mut data.blocks) {
            if let Some((last, last_bytes)) = kept.last()
                && start < last.saturating_add(last_bytes.len() as u64)
            {
                continue;
            }
            kept.push((start, bytes));
        }
        data.blocks = kept;
        match image.info.format.as_str() {
            "elf" => {
                match image.elf_relative_relocations(MAX_RELOCATIONS) {
                    Ok((rows, more)) => {
                        if more {
                            data.complete = false;
                        }
                        data.relative = rows.into_iter().collect();
                    }
                    Err(_) => data.complete = false,
                }
                match elf_symbol_relocations(image) {
                    Some((bound, defined, complete)) => {
                        data.complete &= complete;
                        data.bound = bound;
                        data.defined = defined;
                    }
                    None => data.complete = false,
                }
            }
            "macho" => data.fixups = image.macho_fixups(),
            _ => {}
        }
        data
    }

    pub(crate) fn bytes(&self, address: u64, length: usize) -> Option<&[u8]> {
        let position = self
            .blocks
            .partition_point(|(start, _)| *start <= address)
            .checked_sub(1)?;
        let (start, bytes) = &self.blocks[position];
        let at = usize::try_from(address - start).ok()?;
        bytes.get(at..at.checked_add(length)?)
    }

    pub(crate) fn raw64(&self, address: u64) -> Option<u64> {
        Some(u64::from_le_bytes(self.bytes(address, 8)?.try_into().ok()?))
    }

    pub(crate) fn u32(&self, address: u64) -> Option<u32> {
        Some(u32::from_le_bytes(self.bytes(address, 4)?.try_into().ok()?))
    }

    pub(crate) fn i32(&self, address: u64) -> Option<i32> {
        self.u32(address).map(|value| value as i32)
    }

    /// The name of the symbol the loader binds the slot to.
    pub(crate) fn bound(&self, address: u64) -> Option<&str> {
        if let Some(name) = self.bound.get(&address) {
            return Some(name);
        }
        let table = self.fixups.as_ref()?;
        let fixup = table.at(address)?;
        match fixup.target {
            crate::macho_fixups::FixupTarget::Bind { import, .. } => {
                let name = table.import(import)?.name.as_deref()?;
                Some(name.strip_prefix('_').unwrap_or(name))
            }
            _ => None,
        }
    }

    /// Whether the loader writes a pointer into the slot.
    pub(crate) fn relocated(&self, address: u64) -> bool {
        self.relative.contains_key(&address)
            || self.bound.contains_key(&address)
            || self
                .fixups
                .as_ref()
                .is_some_and(|table| table.at(address).is_some())
    }

    /// The pointer the slot holds once loaded, when it is not a bind. A
    /// number that equals an address is none where the loader would have to
    /// change an address there and does not.
    pub(crate) fn pointer(&self, address: u64) -> Option<u64> {
        if let Some(&addend) = self.relative.get(&address) {
            return Some(addend);
        }
        if let Some(&value) = self.defined.get(&address) {
            return Some(value);
        }
        if self.bound.contains_key(&address) {
            return None;
        }
        if let Some(table) = &self.fixups
            && let Some(fixup) = table.at(address)
        {
            return match fixup.target {
                crate::macho_fixups::FixupTarget::Rebase { target, .. } => Some(target),
                _ => None,
            };
        }
        let raw = self.raw64(address)?;
        let placed = raw == 0
            || self
                .loader
                .as_ref()
                .is_none_or(|loader| loader.loaded(address, raw).relocation.is_some());
        placed.then_some(raw)
    }

    pub(crate) fn is_code(&self, address: u64) -> bool {
        // Mach-O maps headers and constants in the executable segment: only
        // sections that declare instructions hold code.
        if let Some(table) = &self.fixups
            && !table.sections.is_empty()
        {
            return table.is_instruction_address(address);
        }
        let position = self.code.partition_point(|&(start, _)| start <= address);
        position > 0 && address < self.code[position - 1].1
    }

    pub(crate) fn contains(&self, address: u64) -> bool {
        self.bytes(address, 1).is_some()
    }

    /// A NUL-terminated string at `address`, from the data blocks or the
    /// image (Mach-O keeps type names in `__TEXT`).
    pub(crate) fn c_string(&self, image: &Image, address: u64) -> Option<String> {
        self.text(image, address).ok().flatten()
    }

    /// Whether the text at `address` is longer than the names read
    /// ([`MAX_NAME_BYTES`]).
    fn name_too_long(&self, image: &Image, address: u64) -> bool {
        self.text(image, address).is_err()
    }

    /// The text at `address`: `Err` when it is longer than the names read.
    fn text(&self, image: &Image, address: u64) -> Result<Option<String>, ()> {
        let position = self
            .blocks
            .partition_point(|(start, _)| *start <= address)
            .checked_sub(1);
        let rest = position.and_then(|position| {
            let (start, bytes) = &self.blocks[position];
            let at = usize::try_from(address - start).ok()?;
            bytes.get(at..).filter(|rest| !rest.is_empty())
        });
        let mut read = Vec::new();
        let text = if let Some(rest) = rest {
            let rest = &rest[..rest.len().min(MAX_NAME_BYTES + 1)];
            match rest.iter().position(|&byte| byte == 0) {
                Some(end) => &rest[..end],
                None if rest.len() > MAX_NAME_BYTES => return Err(()),
                None => return Ok(None),
            }
        } else {
            loop {
                let Some(next) = address
                    .checked_add(read.len() as u64)
                    .and_then(|at| image.read_mapped_prefix(at, 1024).ok())
                else {
                    return Ok(None);
                };
                if let Some(end) = next.bytes.iter().position(|&byte| byte == 0) {
                    read.extend_from_slice(&next.bytes[..end]);
                    break;
                }
                if next.bytes.len() < 1024 {
                    return Ok(None);
                }
                read.extend_from_slice(&next.bytes);
                if read.len() > MAX_NAME_BYTES {
                    return Err(());
                }
            }
            &read[..]
        };
        if text.len() > MAX_NAME_BYTES {
            return Err(());
        }
        if text.len() > SHORT_NAME {
            let left = self.long_names.get().checked_sub(text.len()).ok_or(())?;
            self.long_names.set(left);
        }
        Ok(String::from_utf8(text.to_vec()).ok())
    }

    /// The addresses for which `wanted` holds that pointers in the data hold.
    fn pointers(&self, wanted: &dyn Fn(u64) -> bool) -> BTreeSet<u64> {
        let words = self.words().filter_map(|word| {
            // Without fixups a word holds its pointer, or a relocation does.
            if self.fixups.is_none() && !self.raw64(word).is_some_and(wanted) {
                return None;
            }
            self.pointer(word)
        });
        self.relative
            .values()
            .chain(self.defined.values())
            .copied()
            .chain(words)
            .filter(|&value| wanted(value))
            .collect()
    }

    /// Every 8-byte aligned word address of the data, with its block.
    pub(crate) fn words(&self) -> impl Iterator<Item = u64> + '_ {
        self.blocks.iter().flat_map(|(start, bytes)| {
            let first = start.next_multiple_of(8);
            let end = start + bytes.len() as u64;
            (first..end.saturating_sub(7)).step_by(8)
        })
    }
}

/// Slots of a little-endian ELF64 image that a dynamic relocation binds to
/// a named symbol's address (`R_X86_64_64`, `R_X86_64_GLOB_DAT`,
/// `R_AARCH64_ABS64`, `R_AARCH64_GLOB_DAT`), from `DT_RELA` and `DT_JMPREL`.
/// The flag is false when a bound cut the read. `None` for an image whose
/// dynamic table cannot be read; an image without one has no binds.
#[allow(clippy::type_complexity)]
pub(crate) fn elf_symbol_relocations(
    image: &Image,
) -> Option<(HashMap<u64, String>, HashMap<u64, u64>, bool)> {
    // x86-64 R_X86_64_64 and GLOB_DAT; AArch64 R_AARCH64_ABS64 and
    // GLOB_DAT.
    let (bound, defined, _, complete) = elf_symbol_relocations_of(image, &[1, 6], &[257, 1025])?;
    Some((bound, defined, complete))
}

/// [`elf_symbol_relocations`] of an x86-64 image, `JUMP_SLOT` included, and
/// what is added to a symbol this image does not define, by slot, where that
/// is not zero.
#[allow(clippy::type_complexity)]
pub(crate) fn elf_symbol_relocations_with_addends(
    image: &Image,
) -> Option<(
    HashMap<u64, String>,
    HashMap<u64, u64>,
    HashMap<u64, u64>,
    bool,
)> {
    elf_symbol_relocations_of(image, &[1, 6, 7], &[])
}

/// The places of an x86-64 image the loader copies from another image
/// (`R_X86_64_COPY`), and whether it calls functions of this image that
/// answer relocations (`R_X86_64_IRELATIVE`) before it has relocated it.
pub(crate) fn elf_loader_actions(image: &Image) -> Option<(Vec<u64>, bool)> {
    let (copied, resolved, _, _) = elf_symbol_relocations_of(image, &[5, 37], &[])?;
    Some((
        copied.keys().copied().collect(),
        resolved.keys().any(|slot| !copied.contains_key(slot)),
    ))
}

/// The name at `offset` of the string table at `strings`, when it is UTF-8
/// and at most [`MAX_SYMBOL_NAME`] long.
fn symbol_name(image: &Image, strings: u64, size: u64, offset: u64) -> Option<String> {
    let mut bytes = Vec::new();
    let mut at = offset;
    while at < size && bytes.len() <= MAX_SYMBOL_NAME {
        // Most names are short, and one read is at most a mapped page.
        let want = if bytes.is_empty() { SHORT_NAME } else { 4096 };
        let want = (size - at).min(want as u64) as usize;
        let read = image
            .read_mapped_bytes(strings.checked_add(at)?, want)
            .ok()?;
        if let Some(end) = read.bytes.iter().position(|&byte| byte == 0) {
            bytes.extend_from_slice(&read.bytes[..end]);
            return String::from_utf8(bytes)
                .ok()
                .filter(|name| name.len() <= MAX_SYMBOL_NAME);
        }
        bytes.extend_from_slice(&read.bytes);
        at += want as u64;
    }
    None
}

/// [`elf_symbol_relocations`] for the relocation types `x86_64` (or
/// `aarch64`) lists.
#[allow(clippy::type_complexity)]
fn elf_symbol_relocations_of(
    image: &Image,
    x86_64: &[u64],
    aarch64: &[u64],
) -> Option<(
    HashMap<u64, String>,
    HashMap<u64, u64>,
    HashMap<u64, u64>,
    bool,
)> {
    const RELA: u64 = 24;
    const SYMBOL: u64 = 24;
    let mut bound = HashMap::new();
    let mut defined = HashMap::new();
    let mut addends = HashMap::new();
    let Ok(dynamic) = image.elf_dynamic_bytes() else {
        return None;
    };
    let Some((dynamic, _)) = dynamic else {
        return Some((bound, defined, addends, true));
    };
    let wanted: &[u64] = match image.info.architecture.as_str() {
        "x86_64" => x86_64,
        "aarch64" => aarch64,
        _ => return Some((bound, defined, addends, true)),
    };
    let word = |bytes: &[u8], at: usize| -> Option<u64> {
        Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
    };
    let mut tags: HashMap<u64, u64> = HashMap::new();
    for row in dynamic.chunks_exact(16) {
        let (Some(tag), Some(value)) = (word(row, 0), word(row, 8)) else {
            break;
        };
        if tag == 0 {
            break;
        }
        tags.entry(tag).or_insert(value);
    }
    let (Some(&symbols), Some(&strings), Some(&strings_size)) =
        (tags.get(&6), tags.get(&5), tags.get(&10))
    else {
        return Some((bound, defined, addends, true));
    };
    // Name (`None`: not read) and value (0: not of this image) by symbol;
    // `None` for a symbol whose row could not be read.
    let mut names: HashMap<u64, Option<(Option<String>, u64)>> = HashMap::new();
    let mut complete = true;
    let mut long_names = MAX_LONG_NAMES;
    let mut remaining = MAX_RELOCATIONS as u64;
    let tables = [
        (tags.get(&7), tags.get(&8), true),
        (tags.get(&23), tags.get(&2), tags.get(&20) == Some(&7)),
    ];
    for (address, size, rela) in tables {
        let (Some(&address), Some(&size), true) = (address, size, rela) else {
            continue;
        };
        let rows = size / RELA;
        if rows > remaining {
            complete = false;
        }
        let rows = rows.min(remaining);
        remaining -= rows;
        let mut row = 0;
        while row < rows {
            // The image reads at most 4 KiB at once.
            let batch = (rows - row).min(170);
            let Some(start) = address.checked_add(row * RELA) else {
                complete = false;
                break;
            };
            let Ok(read) = image.read_mapped_bytes(start, (batch * RELA) as usize) else {
                complete = false;
                break;
            };
            for entry in read.bytes.chunks_exact(RELA as usize) {
                let (Some(slot), Some(info)) = (word(entry, 0), word(entry, 8)) else {
                    continue;
                };
                let symbol = info >> 32;
                if symbol == 0 && info == 37 && wanted.contains(&37) {
                    defined.insert(slot, word(entry, 16).unwrap_or(0));
                }
                if symbol == 0 || !wanted.contains(&(info & 0xffff_ffff)) {
                    continue;
                }
                let name = names.entry(symbol).or_insert_with(|| {
                    let row = symbols.checked_add(symbol.checked_mul(SYMBOL)?)?;
                    let read = image.read_mapped_bytes(row, SYMBOL as usize).ok()?;
                    let offset =
                        u64::from(u32::from_le_bytes(read.bytes.get(..4)?.try_into().ok()?));
                    let section = u16::from_le_bytes(read.bytes.get(6..8)?.try_into().ok()?);
                    let value = if section == 0 {
                        0
                    } else {
                        word(&read.bytes, 8)?
                    };
                    Some((symbol_name(image, strings, strings_size, offset), value))
                });
                let (name, value) = match name {
                    Some((name, value)) => (name.as_deref(), *value),
                    None => (None, 0),
                };
                // Each slot keeps a copy of the name.
                let name = name.filter(|name| {
                    name.len() <= SHORT_NAME
                        || long_names
                            .checked_sub(name.len())
                            .map(|left| long_names = left)
                            .is_some()
                });
                // The loader writes the slot whatever is known of the
                // symbol: the word in the file is not its value.
                complete &= name.is_some() || value != 0;
                bound.insert(slot, name.unwrap_or(UNREAD_NAME).to_owned());
                let addend = word(entry, 16).unwrap_or(0);
                if value != 0 {
                    defined.insert(slot, value.wrapping_add(addend));
                } else if addend != 0 {
                    addends.insert(slot, addend);
                }
            }
            row += batch;
        }
    }
    Some((bound, defined, addends, complete))
}

/// Names of the index, read once: data symbols, imports, functions.
pub(crate) struct Symbols {
    /// Data names by address.
    pub data: HashMap<u64, Vec<String>>,
    /// Import slot names by address (ELF symbol relocations, PE IAT).
    pub imports: HashMap<u64, String>,
    /// Function names by address (raw, as the tables spell them).
    pub functions: Vec<(u64, String)>,
    /// The address of every name other than an import's: where an object
    /// or a function starts.
    pub starts: BTreeSet<u64>,
}

impl Symbols {
    fn read(index: &FunctionIndex, macho: bool) -> Self {
        let mut data: HashMap<u64, Vec<String>> = HashMap::new();
        let mut imports = HashMap::new();
        let mut functions = Vec::new();
        let mut starts = BTreeSet::new();
        for ordinal in 0..index.name_count() {
            let name = index.name(ordinal);
            if name.inferred_from.is_some() || name.name.is_empty() {
                continue;
            }
            if !matches!(name.kind, NameKind::Import | NameKind::ImportThunk) {
                starts.insert(name.address);
            }
            let text = if macho {
                name.name.strip_prefix('_').unwrap_or(name.name)
            } else {
                name.name
            };
            match name.kind {
                NameKind::Import => {
                    imports
                        .entry(name.address)
                        .or_insert_with(|| text.to_owned());
                }
                NameKind::Data => {
                    let row = data.entry(name.address).or_default();
                    if row.len() < 4 {
                        row.push(text.to_owned());
                    }
                }
                NameKind::Function => {
                    if name.function.is_some() {
                        functions.push((name.address, text.to_owned()));
                    }
                }
                NameKind::ImportThunk => {}
            }
        }
        Self {
            data,
            imports,
            functions,
            starts,
        }
    }
}

/// Build the model of `image`. `index` gives symbol and import names;
/// `refs`, when given, gives the code that stores vtable addresses
/// (constructors, destructors, vtables without RTTI); `loader`, the image's
/// relocations, tells addresses in the data from numbers equal to one.
pub fn build(
    image: &Image,
    index: &FunctionIndex,
    refs: Option<&QuickRefs>,
    loader: Option<Loader>,
) -> ClassModel {
    let mut model = ClassModel::empty(image);
    let supported = matches!(
        (image.info.format.as_str(), image.info.architecture.as_str()),
        ("pe" | "elf" | "macho", "x86_64") | ("elf" | "macho", "aarch64")
    );
    if !supported {
        model.unsupported = Some(format!(
            "C++ RTTI is read from 64-bit PE x86-64, ELF and Mach-O (x86-64, AArch64) images; \
             this is {} {}",
            image.info.format, image.info.architecture
        ));
        return model;
    }
    let macho = image.info.format == "macho";
    let groups = Groups::read(image);
    let symbols = Symbols::read(index, macho);
    let mut data = Data::read(image, loader);
    if !data.complete {
        model.reason(format!(
            "data read up to {MAX_DATA_BYTES} bytes or the relocation tables were cut"
        ));
    }
    // Import names of data slots (ELF R_*_64 against a symbol, PE IAT).
    for (&address, name) in &symbols.imports {
        data.bound.entry(address).or_insert_with(|| name.clone());
    }
    if image.info.format == "pe" {
        let base = image.pe_discovery_exports(1).ok().map(|(base, _)| base);
        if let Some(base) = base {
            msvc::read(image, &data, base, &mut model);
        }
        if model.classes.is_empty() {
            itanium::mingw_pseudo_relocations(&mut data, &symbols, base.unwrap_or(0));
            model.vtables.clear();
            itanium::read(image, &data, &symbols, &groups, &mut model);
        }
    } else {
        itanium::read(image, &data, &symbols, &groups, &mut model);
    }
    model.finish();
    itanium::symbol_members(&symbols, &mut model);
    if let Some(refs) = refs {
        stores(image, &data, refs, index, &mut model);
    }
    let ends_known = end_tables(image, &data, &symbols, refs, &groups, &mut model);
    model.finish();
    if let Some((found, unknown)) = refs
        .filter(|_| ends_known)
        .and_then(|refs| entered_elsewhere(image, &data, &symbols, index, refs, &groups, &model))
    {
        model.entered_elsewhere = Some(found);
        model.extent_unknown = unknown;
    }
    model.symbol_vtables = symbol_vtables(&groups, &model);
    model.deleting = folding::deleting_destructors(image, &data, &model);
    model.pure = folding::pure_routines(image, index, &model);
    model
}

/// The sized symbols of an ELF image's vtable groups (`_ZTV`, `_ZTC`).
pub(crate) struct Groups {
    /// `(start, size, _ZTV)`, ascending.
    rows: Vec<(u64, u64, bool)>,
    /// All were read; `rows` is empty otherwise.
    pub complete: bool,
}

impl Groups {
    pub(crate) fn read(image: &Image) -> Self {
        match image.elf_vtable_extents(MAX_OBJECTS) {
            Ok((mut rows, false)) => {
                rows.sort_unstable();
                Self {
                    rows,
                    complete: true,
                }
            }
            _ => Self {
                rows: Vec::new(),
                complete: false,
            },
        }
    }

    /// The groups starting at or before `address`, the nearest first.
    fn before(&self, address: u64) -> impl Iterator<Item = &(u64, u64, bool)> {
        self.rows[..self.rows.partition_point(|&(start, ..)| start <= address)]
            .iter()
            .rev()
            .take(MAX_COVERING)
    }

    /// The end of the group `address` lies in.
    fn end_of(&self, address: u64) -> Option<u64> {
        self.before(address)
            .map(|&(start, size, _)| start.saturating_add(size))
            .filter(|&end| end > address)
            .max()
    }
}

/// [`ClassModel::symbol_vtables`]; empty when the symbols are not read
/// whole.
fn symbol_vtables(groups: &Groups, model: &ClassModel) -> BTreeSet<u64> {
    model
        .vtables
        .iter()
        .filter(|table| {
            let Some(header) = table.address.checked_sub(16) else {
                return false;
            };
            table.source == Source::ItaniumRtti
                && groups.before(header).any(|&(start, size, whole)| {
                    whole
                        && start
                            .checked_add(size)
                            .is_some_and(|end| table.address < end)
                })
        })
        .map(|table| table.address)
        .collect()
}

/// The end of the section (or segment) holding `address`: no table runs
/// past it.
fn section_end(image: &Image, address: u64) -> u64 {
    image
        .info
        .segments
        .iter()
        .filter(|segment| {
            segment.address <= address && address - segment.address < segment.memory_size
        })
        .map(|segment| segment.address.saturating_add(segment.memory_size))
        .min()
        .unwrap_or(address)
}

/// Where other data can start inside a run of function addresses.
pub(crate) struct Starts {
    /// The addresses in use, with the reason a table ends there
    /// ([`Vtable::end`]).
    addresses: BTreeMap<u64, &'static str>,
    /// The sections of an ELF image's data, ascending.
    sections: Vec<(u64, u64)>,
    /// False when the exports of a PE image were not all read.
    pub complete: bool,
}

impl Starts {
    /// The addresses for which `wanted` holds and that something uses as
    /// the start of data: a symbol or export names it, a pointer in any
    /// data section holds it, or (with the reference index) code takes the
    /// address or writes there.
    pub(crate) fn read(
        image: &Image,
        data: &Data,
        symbols: &Symbols,
        refs: Option<&QuickRefs>,
        wanted: &dyn Fn(u64) -> bool,
    ) -> Self {
        let mut addresses: BTreeMap<u64, &'static str> = symbols
            .starts
            .iter()
            .copied()
            .filter(|&address| wanted(address))
            .map(|address| (address, "next_symbol"))
            .collect();
        let mut complete = true;
        // PE exports of data (the function index names only code).
        if image.info.format == "pe" {
            match image.pe_export_addresses(MAX_EXPORTS) {
                Ok((exports, cut)) => {
                    complete = !cut;
                    for address in exports.into_iter().filter(|&address| wanted(address)) {
                        addresses.entry(address).or_insert("next_symbol");
                    }
                }
                Err(_) => complete = false,
            }
        }
        for value in data.pointers(wanted) {
            addresses.entry(value).or_insert("referenced");
        }
        if let Some(refs) = refs {
            for ordinal in 0..refs.len() {
                let row = refs.row(ordinal);
                if matches!(
                    row.kind,
                    RefKind::DataAddress
                        | RefKind::ImmediateAddress
                        | RefKind::DataWrite
                        | RefKind::DataReadWrite
                ) && wanted(row.target)
                {
                    addresses.entry(row.target).or_insert("referenced");
                }
            }
        }
        let mut sections: Vec<(u64, u64)> = image
            .named_data_section_ranges()
            .into_iter()
            .map(|(_, start, end)| (start, end))
            .collect();
        sections.sort_unstable();
        Self {
            addresses,
            sections,
            complete,
        }
    }

    /// Add addresses that code uses, as [`Self::read`] does.
    pub(crate) fn add(&mut self, addresses: impl IntoIterator<Item = u64>) {
        for address in addresses {
            self.addresses.entry(address).or_insert("referenced");
        }
    }

    /// Whether a symbol or export names the address: other data begins there
    /// for certain. An address that only code or data uses can also be one
    /// inside a table: g++ takes that of `array - 8` for `array[i - 1]`.
    pub(crate) fn named(&self, address: u64) -> bool {
        self.addresses.get(&address) == Some(&"next_symbol")
    }

    /// The end of the section that holds data at `table`.
    pub(crate) fn limit(&self, image: &Image, table: u64) -> u64 {
        let mut end = section_end(image, table);
        let after = self.sections.partition_point(|&(start, _)| start <= table);
        if let Some(&(_, own)) = after.checked_sub(1).map(|at| &self.sections[at])
            && table < own
        {
            end = end.min(own);
        }
        end
    }

    /// Where data that begins at `table` ends at the latest, and why: the
    /// end of its section, or the next address in use.
    pub(crate) fn end(&self, image: &Image, table: u64) -> (u64, &'static str) {
        let end = self.limit(image, table);
        match self
            .addresses
            .range(table.saturating_add(1)..)
            .next()
            .filter(|&(&at, _)| at < end)
        {
            Some((&at, &why)) => (at, why),
            None => (end, "section_end"),
        }
    }

    /// End a table before other data that its slots ran into. The size its
    /// sized symbol states (`group_end`) is certain: nothing in it is other
    /// data.
    pub(crate) fn end_table(&self, image: &Image, group_end: Option<u64>, table: &mut Vtable) {
        let (end, why) = match group_end {
            Some(end) => (end.min(section_end(image, table.address)), "symbol_end"),
            None => self.end(image, table.address),
        };
        let keep = usize::try_from(end.saturating_sub(table.address) / 8).unwrap_or(usize::MAX);
        if keep < table.slots.len() {
            table.slots.truncate(keep);
            table.end = why;
        }
    }
}

/// End each vtable before other data that its slots ran into: at the end
/// of its section (`section_end`), at the end of the sized ELF symbol of
/// its vtable group (`symbol_end`), at the first address past its address
/// point that a symbol or export names (`next_symbol`), and at the first
/// one that a pointer in data holds or, with the reference index, code takes
/// the address of or writes (`referenced`). A slot past that is no slot of
/// the table.
/// False when the exports of a PE image were not all read.
fn end_tables(
    image: &Image,
    data: &Data,
    symbols: &Symbols,
    refs: Option<&QuickRefs>,
    groups: &Groups,
    model: &mut ClassModel,
) -> bool {
    let mut spans: Vec<(u64, u64)> = model
        .vtables
        .iter()
        .map(|table| {
            (
                table.address,
                table.address.wrapping_add(8 * table.slots.len() as u64),
            )
        })
        .filter(|&(start, end)| start < end)
        .collect();
    spans.sort_unstable();
    let interior = |value: u64| {
        let after = spans.partition_point(|&(start, _)| start < value);
        after > 0 && value < spans[after - 1].1
    };
    let starts = Starts::read(image, data, symbols, refs, &interior);
    for table in &mut model.vtables {
        starts.end_table(image, groups.end_of(table.address), table);
    }
    starts.complete
}

/// Per function, the slots holding it past what is known of their
/// tables' extent: `(table address point, slot address)`.
type ExtentUnknown = BTreeMap<u64, Vec<(u64, u64)>>;

/// An ELF section of the loader's or unwinder's tables.
fn loader_table(name: &str) -> bool {
    name.starts_with(".rel")
        || name.starts_with(".dyn")
        || name.starts_with(".gnu")
        || name.starts_with(".note")
        || name.starts_with(".eh_frame")
        || matches!(
            name,
            ".hash" | ".gcc_except_table" | ".interp" | ".symtab" | ".strtab"
        )
}

/// The functions vtable slots hold that may be entered, or named, other
/// than through a vtable slot. Every code byte of the image is read, not
/// only the code the function index covers:
///
/// - code of the index's functions: each reference the reference index
///   decoded there (calls, jumps, addresses computed, read or written,
///   immediates);
/// - other code (between and after those functions; padding, `nop` and
///   `int3`, is no code, nor are the loader's and the unwinder's tables and
///   an ELF image's own headers where a segment maps them): each 32-bit displacement that, from the end of an
///   instruction it may belong to (`call`, `jmp`, `jcc` and `rip`-relative
///   operands with up to four immediate bytes after them), reaches the
///   function, unless it is 0 (an instruction going on to the next);
/// - a vtable's end: its slots stop before the first address past its
///   address point that a data symbol names or something above refers to,
///   and at the end of its section; a function in a slot past that is
///   held by no proven table;
/// - absolute addresses: in a position-independent ELF image (one linked
///   at 0 whose data the loader relocates), each relocation (relative,
///   absolute, GOT or PLT slot) that writes the function's address outside
///   a vtable slot, as the image can hold an absolute address nowhere else;
///   in any other image, each 64-bit (and, below 4 GiB, 32-bit) word equal
///   to it at any byte of the other code and of the data other than the
///   loader's and the unwinder's tables (relocations, symbols, unwind data)
///   and the vtable slots;
/// - symbols: each name of the function that is not an Itanium member of
///   the class [`virtual_calls::vtable_class`] gives it, or of a class
///   placing that class at offset 0 (a function folded with another one
///   has both names).
///
/// A byte sequence that only looks like a reference counts too: the set
/// may hold functions nothing else enters, never miss one that something
/// does. `None` for an image other than PE or ELF x86-64, or one whose
/// data, code or reference index is not read whole.
fn entered_elsewhere(
    image: &Image,
    data: &Data,
    symbols: &Symbols,
    index: &FunctionIndex,
    refs: &QuickRefs,
    groups: &Groups,
    model: &ClassModel,
) -> Option<(BTreeSet<u64>, ExtentUnknown)> {
    let elf = image.info.format == "elf";
    let coverage = &refs.header.coverage;
    if image.info.architecture != "x86_64"
        || !(elf || image.info.format == "pe")
        || !data.complete
        || refs.header.function_index_id != index.index_id()
        || coverage.unreadable_functions > 0
        || coverage.row_limit_reached
        || coverage.decode_limit_reached
    {
        return None;
    }
    let targets: HashSet<u64> = model.slot_functions.keys().copied().collect();
    let mut found = BTreeSet::new();
    let (Some(&low), Some(&high)) = (targets.iter().min(), targets.iter().max()) else {
        return Some((found, BTreeMap::new()));
    };
    let narrow = high <= u64::from(u32::MAX);
    let slots: HashSet<u64> = model
        .vtables
        .iter()
        .flat_map(|table| {
            table
                .slots
                .iter()
                .enumerate()
                .filter(|(_, target)| matches!(target, SlotTarget::Code(_)))
                .map(move |(slot, _)| table.address.wrapping_add(8 * slot as u64))
        })
        .collect();
    let hit = |value: u64| (low..=high).contains(&value) && targets.contains(&value);
    // The slots of each table, past its address point: an address there
    // that something refers to starts other data, which the table's end
    // (inferred) may have run into.
    let mut spans: Vec<(u64, u64)> = model
        .vtables
        .iter()
        .map(|table| {
            (
                table.address,
                table.address.wrapping_add(8 * table.slots.len() as u64),
            )
        })
        .filter(|&(start, end)| start < end)
        .collect();
    spans.sort_unstable();
    let interior = |value: u64| {
        let after = spans.partition_point(|&(start, _)| start < value);
        after > 0 && value < spans[after - 1].1
    };
    // A data symbol (an export, an ELF object) names other data.
    let mut inside: BTreeSet<u64> = symbols
        .data
        .keys()
        .copied()
        .filter(|&address| interior(address))
        .collect();
    // ELF slots the loader writes with a symbol's address (absolute, GOT
    // and PLT slots), for a symbol this image defines.
    let defined = if elf {
        let (_, defined, _, complete) = elf_symbol_relocations_of(image, &[1, 6, 7], &[])?;
        // Relocations in a table the model does not read (`DT_REL`,
        // `DT_RELR`, Android's packed tables) may write any address.
        let other_tables = image.elf_dynamic_bytes().ok()?.is_some_and(|(dynamic, _)| {
            dynamic.as_chunks::<16>().0.iter().any(|row| {
                let tag = u64::from_le_bytes(row[..8].try_into().unwrap_or_default());
                matches!(tag, 17 | 36 | 0x6000_000f | 0x6000_0011)
            })
        });
        if !complete || other_tables {
            return None;
        }
        defined
    } else {
        HashMap::new()
    };
    let position_independent = elf
        && image
            .info
            .segments
            .iter()
            .map(|segment| segment.address)
            .min()
            .is_some_and(|base| base < 0x10000)
        && (!data.relative.is_empty() || !defined.is_empty());
    for (slot, value) in data.relative.iter().chain(&defined) {
        if hit(*value) && !slots.contains(slot) {
            found.insert(*value);
        }
        if interior(*value) {
            inside.insert(*value);
        }
    }
    // Words equal to a function's address at every byte of `bytes` (at
    // `start`), other than the vtable slots holding it, and words that
    // point into a table.
    let words =
        |start: u64, bytes: &[u8], found: &mut BTreeSet<u64>, inside: &mut BTreeSet<u64>| {
            for at in 0..bytes.len() {
                let address = start.wrapping_add(at as u64);
                if let Some(word) = bytes.get(at..at + 8) {
                    let value = u64::from_le_bytes(word.try_into().unwrap_or_default());
                    if hit(value) && !slots.contains(&address) {
                        found.insert(value);
                    }
                    if interior(value) {
                        inside.insert(value);
                    }
                }
                if narrow && let Some(word) = bytes.get(at..at + 4) {
                    let value = u64::from(u32::from_le_bytes(word.try_into().unwrap_or_default()));
                    if hit(value)
                        && !slots.contains(&address)
                        && !slots.contains(&address.wrapping_sub(4))
                    {
                        found.insert(value);
                    }
                    if interior(value) {
                        inside.insert(value);
                    }
                }
            }
        };
    for ordinal in 0..refs.len() {
        let row = refs.row(ordinal);
        if row.kind != RefKind::DataPointer && hit(row.target) {
            found.insert(row.target);
        }
        if interior(row.target) {
            inside.insert(row.target);
        }
    }
    // The code the reference index decoded: each function's extent, up to
    // its decode bound.
    let mut decoded: Vec<(u64, u64)> = (0..index.len())
        .map(|ordinal| index.function(ordinal))
        .filter(|function| function.end > function.address)
        .map(|function| {
            let bound = function
                .address
                .saturating_add(crate::quick_refs::MAX_FUNCTION_BYTES);
            (function.address, function.end.min(bound))
        })
        .collect();
    decoded.sort_unstable();
    let mut read = 0u64;
    // The loader's and unwinder's tables of an ELF image (the blocks
    // already leave out those of a PE image).
    let tables: Vec<(u64, u64)> = image
        .info
        .segments
        .iter()
        .filter(|segment| elf && segment.name.as_deref().is_some_and(loader_table))
        .map(|segment| {
            (
                segment.address,
                segment.address.saturating_add(segment.memory_size),
            )
        })
        .collect();
    // The same tables by section, where an ELF image's segments do not
    // name them: sections that hold no instructions, as GNU C can give
    // code a section of such a name.
    let loader_sections: Vec<(u64, u64)> = if elf {
        image
            .named_data_section_ranges()
            .into_iter()
            .filter(|(name, _, _)| loader_table(name))
            .map(|(_, start, end)| (start, end))
            .collect()
    } else {
        Vec::new()
    };
    if !position_independent {
        for (start, bytes) in &data.blocks {
            if tables
                .iter()
                .any(|&(from, to)| *start >= from && *start < to)
            {
                continue;
            }
            read += bytes.len() as u64;
            words(*start, bytes, &mut found, &mut inside);
        }
    }
    let mut code: Vec<&crate::image::Segment> = image
        .info
        .segments
        .iter()
        .filter(|segment| segment.executable)
        .collect();
    code.sort_by_key(|segment| segment.address);
    let mut covered = 0u64;
    for segment in code {
        let backed = segment.file_size.min(segment.memory_size);
        // Sections inside a segment already read.
        let skip = covered.saturating_sub(segment.address).min(backed);
        let start = segment.address.saturating_add(skip);
        let length = backed - skip;
        if length == 0 {
            continue;
        }
        read += length;
        if read > MAX_SCAN_BYTES {
            return None;
        }
        let mut bytes = Vec::with_capacity(length as usize);
        while (bytes.len() as u64) < length {
            let want = (length - bytes.len() as u64).min(READ_WINDOW as u64) as usize;
            let chunk = image
                .read_code(start.wrapping_add(bytes.len() as u64), want)
                .ok()?;
            if chunk.is_empty() {
                return None;
            }
            bytes.extend_from_slice(&chunk);
        }
        bytes.truncate(length as usize);
        // Bytes of no decoded function that are not padding.
        let mut other = vec![true; bytes.len()];
        let end = start.saturating_add(length);
        let first = decoded.partition_point(|&(_, to)| to <= start);
        for &(from, to) in decoded[first..].iter().take_while(|&&(from, _)| from < end) {
            if to <= start {
                continue;
            }
            let from = (from.max(start) - start) as usize;
            let to = (to.min(end) - start) as usize;
            other[from..to].fill(false);
        }
        // The loader's tables, and the ELF header with its program
        // headers where a segment maps the start of the file: no code or
        // data of the program refers from there.
        for &(from, to) in tables.iter().chain(&loader_sections) {
            if from < end && to > start {
                let from = (from.max(start) - start) as usize;
                let to = (to.min(end) - start) as usize;
                other[from..to].fill(false);
            }
        }
        if elf && bytes.starts_with(b"\x7fELF") && bytes.len() >= 64 {
            let half = |at: usize| usize::from(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
            let program_headers =
                u64::from_le_bytes(bytes[0x20..0x28].try_into().unwrap_or_default());
            let headers_end = usize::try_from(program_headers)
                .ok()
                .and_then(|offset| offset.checked_add(half(0x36).checked_mul(half(0x38))?))
                // Headers past the first page are not where a loader
                // looks: only the ELF header is skipped then.
                .filter(|&end| end <= 4096)
                .map_or(64, |end| end.max(64))
                .min(bytes.len());
            other[..headers_end].fill(false);
        }
        let mut at = 0;
        while at < bytes.len() {
            let size = if other[at] { padding(&bytes[at..]) } else { 0 };
            if size == 0 {
                at += 1;
            } else {
                let size = size.min(bytes.len() - at);
                other[at..at + size].fill(false);
                at += size;
            }
        }
        for at in (0..bytes.len()).filter(|&at| other[at]) {
            let address = start.wrapping_add(at as u64);
            if !position_independent {
                words(
                    address,
                    &bytes[at..(at + 8).min(bytes.len())],
                    &mut found,
                    &mut inside,
                );
            }
            let Some(word) = bytes.get(at..at + 4) else {
                continue;
            };
            let displacement = i64::from(i32::from_le_bytes(word.try_into().unwrap_or_default()));
            if displacement == 0 {
                continue;
            }
            for end in [4u64, 5, 6, 8] {
                let target = address.wrapping_add(end).wrapping_add_signed(displacement);
                if hit(target) {
                    found.insert(target);
                }
                if interior(target) {
                    inside.insert(target);
                }
            }
        }
        covered = covered.max(end);
    }
    // A slot is one only where the table's extent is known to reach it
    // (other data the linker placed after a table reads as more slots,
    // and that data may be entered only through a pointer into its
    // middle, so no reference need mark where it starts):
    // - the sized symbol of a vtable group (ELF `_ZTV`, `_ZTC`) covers it;
    // - it is the first slot of an MSVC table (a vftable has one).
    // Another table's header after the words read ends the table but says
    // nothing of the words before it. Slots past those known, or past the
    // section the table starts in, may be other data holding the
    // function: it is held by no proven table.
    let known: Vec<usize> = extents(image, groups, model)
        .into_iter()
        .map(|extent| extent.known)
        .collect();
    // Slots inside the table's section but past its known extent; the
    // rest of the slots read lie in another section, which no object
    // spans.
    let mut unknown = ExtentUnknown::new();
    for (table, &count) in model.vtables.iter().zip(&known) {
        let in_section =
            usize::try_from(section_end(image, table.address).saturating_sub(table.address) / 8)
                .unwrap_or(usize::MAX);
        for (slot, target) in table.slots.iter().enumerate().skip(count) {
            if let SlotTarget::Code(function) = target {
                let at = table.address.wrapping_add(8 * slot as u64);
                let positions = unknown.entry(*function).or_default();
                if slot < in_section && positions.len() < MAX_UNKNOWN_SLOTS {
                    positions.push((table.address, at));
                } else {
                    found.insert(*function);
                }
            }
        }
    }
    for (address, name) in &symbols.functions {
        if !targets.contains(address) || found.contains(address) {
            continue;
        }
        let Some((class, _)) = virtual_calls::vtable_class(model, *address) else {
            continue;
        };
        let member = name
            .starts_with("_Z")
            .then(|| demangle::itanium_symbol(name))
            .flatten()
            .filter(|symbol| symbol.special.is_none())
            .and_then(|symbol| model.class(symbol.scope.as_deref()?));
        if !member.is_some_and(|scope| propagate::at_zero(model, scope).contains(&class)) {
            found.insert(*address);
        }
    }
    unknown.retain(|function, _| !found.contains(function));
    found.extend(unknown.keys().copied());
    Some((found, unknown))
}

/// What the image states of where a vtable's slots lie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extent {
    /// The slots, from the first, that are slots of the table for certain.
    pub known: usize,
    /// The end of the ELF vtable group (`_ZTV`, `_ZTC`) that covers it.
    pub group_end: Option<u64>,
}

/// The [`Extent`] of each vtable of the model.
pub(crate) fn extents(image: &Image, groups: &Groups, model: &ClassModel) -> Vec<Extent> {
    model
        .vtables
        .iter()
        .map(|table| extent(image, groups, table))
        .collect()
}

/// The [`Extent`] of `table`.
pub(crate) fn extent(image: &Image, groups: &Groups, table: &Vtable) -> Extent {
    let in_section =
        usize::try_from(section_end(image, table.address).saturating_sub(table.address) / 8)
            .unwrap_or(usize::MAX);
    let group_end = groups.end_of(table.address);
    let count = if let Some(end) = group_end {
        usize::try_from(end.saturating_sub(table.address) / 8).unwrap_or(usize::MAX)
    } else if table.source == Source::MsvcRtti {
        1
    } else {
        0
    };
    Extent {
        known: count.min(table.slots.len()).min(in_section),
        group_end,
    }
}

/// The length of the padding instruction at the start of `bytes`: `int3`,
/// `nop`, or a multi-byte `nop` (`0f 1f /0`, after `66` and `2e`
/// prefixes). 0 when it is none of those.
fn padding(bytes: &[u8]) -> usize {
    match bytes.first() {
        Some(0x90 | 0xcc) => return 1,
        None => return 0,
        _ => {}
    }
    let prefixes = bytes
        .iter()
        .take(14)
        .take_while(|&&byte| matches!(byte, 0x66 | 0x2e))
        .count();
    let rest = &bytes[prefixes..];
    if prefixes > 0 && rest.first() == Some(&0x90) {
        return prefixes + 1;
    }
    let (Some(0x0f), Some(0x1f), Some(&modrm)) = (rest.first(), rest.get(1), rest.get(2)) else {
        return 0;
    };
    if (modrm >> 3) & 7 != 0 {
        return 0;
    }
    let (mode, rm) = (modrm >> 6, modrm & 7);
    let mut size = 3;
    if mode != 3 && rm == 4 {
        let Some(&sib) = rest.get(3) else {
            return 0;
        };
        size += 1;
        if mode == 0 && sib & 7 == 5 {
            size += 4;
        }
    }
    size += match (mode, rm) {
        (0, 5) => 4,
        (1, _) => 1,
        (2, _) => 4,
        _ => 0,
    };
    prefixes + size
}

/// Code that writes vtable addresses: constructors and destructors of the
/// classes, and vtables without RTTI.
fn stores(
    image: &Image,
    data: &Data,
    refs: &QuickRefs,
    index: &FunctionIndex,
    model: &mut ClassModel,
) {
    model.stores_read = true;
    let containing = |address: u64| match index.containing(address) {
        crate::function_index::Containing::Inside(function) => Some(function.address),
        _ => None,
    };
    // Every address code computes in the data: a table without RTTI ends
    // where another referenced address begins.
    let mut referenced = BTreeSet::new();
    for ordinal in 0..refs.len() {
        let row = refs.row(ordinal);
        if row.kind == RefKind::DataAddress && data.contains(row.target) {
            referenced.insert(row.target);
        }
    }
    let mut tried = BTreeSet::new();
    for ordinal in 0..refs.len() {
        let row = refs.row(ordinal);
        if row.kind != RefKind::DataAddress || !data.contains(row.target) {
            continue;
        }
        if tried.contains(&row.target) && !model.by_address.contains_key(&row.target) {
            continue;
        }
        let Some(function) = containing(row.source) else {
            continue;
        };
        if let Some(&table) = model.by_address.get(&row.target) {
            let stores = &mut model.vtables[table].stores;
            if !stores.contains(&function) && stores.len() < 256 {
                stores.push(function);
            }
            continue;
        }
        // A table without RTTI: at least two code pointers, not preceded
        // by a locator or typeinfo word of a table already known.
        if row.target % 8 != 0 || !stored_after(image, row.source, row.size) {
            continue;
        }
        tried.insert(row.target);
        let mut slots = Vec::new();
        let mut end = "non_code_word";
        for slot in 0..=MAX_SLOTS as u64 {
            if slot == MAX_SLOTS as u64 {
                end = "slot_bound";
                break;
            }
            let at = row.target + 8 * slot;
            if slot > 0 && (model.by_address.contains_key(&at) || referenced.contains(&at)) {
                end = "next_table";
                break;
            }
            match data.pointer(at) {
                Some(value) if data.is_code(value) => slots.push(SlotTarget::Code(value)),
                _ => break,
            }
        }
        if slots.len() < 2 {
            continue;
        }
        // Part of a table group RTTI already explains (its header words).
        let span = row.target..row.target + 8 * slots.len() as u64 + 32;
        if model.by_address.range(span).next().is_some() {
            continue;
        }
        if model.vtables.len() >= MAX_VTABLES {
            model.reason(format!("more than {MAX_VTABLES} vtables"));
            continue;
        }
        let table = model.vtables.len();
        model.vtables.push(Vtable {
            address: row.target,
            class: None,
            offset: 0,
            header: None,
            slots,
            end,
            source: Source::VtableStore,
            stores: vec![function],
        });
        model.by_address.insert(row.target, table);
    }
    // Constructors and destructors of each class: a function that writes
    // one of its address points and is in one of its slots destroys.
    for class in 0..model.classes.len() {
        let mut in_slots = BTreeSet::new();
        let mut writers = BTreeSet::new();
        for &table in &model.classes[class].vtables {
            for target in &model.vtables[table].slots {
                if let SlotTarget::Code(function) = target {
                    in_slots.insert(*function);
                }
            }
            writers.extend(model.vtables[table].stores.iter().copied());
        }
        let known: BTreeSet<u64> = model.classes[class]
            .constructors
            .iter()
            .chain(&model.classes[class].destructors)
            .map(|(address, _)| *address)
            .collect();
        for function in writers {
            if known.contains(&function) {
                continue;
            }
            let entry = (function, Source::VtableStore);
            if in_slots.contains(&function) {
                model.classes[class].destructors.push(entry);
            } else if model.classes[class].constructors.len() < 256 {
                model.classes[class].constructors.push(entry);
            }
        }
    }
}

/// Whether the address that the instruction at `source` computes is
/// stored to memory by the next instructions: x86-64 `lea r, [rip+X]`
/// followed by `mov [m], r` (with at most one register load between, as
/// unoptimised code reloads the object pointer), or AArch64 `add xD, ...`
/// followed within three instructions by `str xD, [...]`. Decoded from the
/// code bytes; what is stored there being an object's vtable pointer is
/// still inferred.
fn stored_after(image: &Image, source: u64, size: u8) -> bool {
    match image.info.architecture.as_str() {
        "x86_64" => {
            let Ok(bytes) = image.read_code(source, 7 + 4 + 8) else {
                return false;
            };
            if bytes.len() < 10 || bytes[1] != 0x8d || bytes[0] & 0xf8 != 0x48 {
                return false;
            }
            let register = ((bytes[0] & 4) << 1) | ((bytes[2] >> 3) & 7);
            let store = |at: usize| -> bool {
                let (Some(&rex), Some(&opcode), Some(&modrm)) =
                    (bytes.get(at), bytes.get(at + 1), bytes.get(at + 2))
                else {
                    return false;
                };
                rex & 0xf8 == 0x48
                    && opcode == 0x89
                    && modrm >> 6 != 3
                    && (((rex & 4) << 1) | ((modrm >> 3) & 7)) == register
            };
            let next = usize::from(size).max(7);
            if store(next) {
                return true;
            }
            // One register load between: `mov r, [m + disp8]` or `mov r, r`.
            match (bytes.get(next), bytes.get(next + 1), bytes.get(next + 2)) {
                (Some(&rex), Some(&0x8b), Some(&modrm)) if rex & 0xf8 == 0x48 => {
                    let length = match modrm >> 6 {
                        3 => 3,
                        1 if modrm & 7 != 4 => 4,
                        0 if modrm & 7 != 4 && modrm & 7 != 5 => 3,
                        _ => return false,
                    };
                    // The load must not overwrite the computed address.
                    ((rex & 4) << 1) | ((modrm >> 3) & 7) != register && store(next + length)
                }
                _ => false,
            }
        }
        "aarch64" => {
            let Ok(bytes) = image.read_code(source, 20) else {
                return false;
            };
            let words: Vec<u32> = bytes
                .chunks_exact(4)
                .map(|word| u32::from_le_bytes([word[0], word[1], word[2], word[3]]))
                .collect();
            // The address register: the destination of the first ADD
            // (immediate, 64-bit) in the window.
            let Some(register) = words
                .iter()
                .take(2)
                .find(|&&word| word & 0xff80_0000 == 0x9100_0000)
                .map(|&word| word & 31)
            else {
                return false;
            };
            words.iter().skip(1).any(|&word| {
                (word & 0xffc0_0000 == 0xf900_0000 || word & 0xffe0_0c00 == 0xf800_0000)
                    && word & 31 == register
            })
        }
        _ => false,
    }
}

type CacheKey = (String, String, bool);

fn cache() -> &'static Mutex<Vec<(CacheKey, Arc<ClassModel>)>> {
    static CACHE: OnceLock<Mutex<Vec<(CacheKey, Arc<ClassModel>)>>> = OnceLock::new();
    CACHE.get_or_init(Default::default)
}

/// The model of a binary, built once per process for its function index
/// (and reference index, when given).
pub fn model_for(
    binary_id: &str,
    image: &Image,
    index: &FunctionIndex,
    refs: Option<&QuickRefs>,
    loader: Option<Loader>,
) -> Arc<ClassModel> {
    let key = (
        binary_id.to_owned(),
        index.index_id().to_owned(),
        refs.is_some(),
    );
    {
        let cache = cache().lock().unwrap_or_else(|error| error.into_inner());
        if let Some((_, model)) = cache.iter().find(|(known, _)| *known == key) {
            return model.clone();
        }
        // A model built with stores also answers a call without them.
        if !key.2
            && let Some((_, model)) = cache
                .iter()
                .find(|(known, _)| known.0 == key.0 && known.1 == key.1)
        {
            return model.clone();
        }
    }
    let model = Arc::new(build(image, index, refs, loader));
    let mut cache = cache().lock().unwrap_or_else(|error| error.into_inner());
    if cache.len() >= MAX_CACHED_MODELS {
        cache.remove(0);
    }
    cache.push((key, model.clone()));
    model
}

/// The model this process holds for exactly this function index and
/// reference-index state.
pub(crate) fn cached_exact(
    binary_id: &str,
    index_id: &str,
    with_refs: bool,
) -> Option<Arc<ClassModel>> {
    let cache = cache().lock().unwrap_or_else(|error| error.into_inner());
    cache
        .iter()
        .rev()
        .find(|(known, _)| known.0 == binary_id && known.1 == index_id && known.2 == with_refs)
        .map(|(_, model)| model.clone())
}

/// Keep a model read from the store, as [`model_for`] keeps one it built.
pub(crate) fn remember(binary_id: &str, index_id: &str, with_refs: bool, model: Arc<ClassModel>) {
    let key = (binary_id.to_owned(), index_id.to_owned(), with_refs);
    let mut cache = cache().lock().unwrap_or_else(|error| error.into_inner());
    if cache.iter().any(|(known, _)| *known == key) {
        return;
    }
    if cache.len() >= MAX_CACHED_MODELS {
        cache.remove(0);
    }
    cache.push((key, model));
}
