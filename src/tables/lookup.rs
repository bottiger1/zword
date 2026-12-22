//! The tables of one image: found from a function that names them or from an
//! address, with what the image, its code and the saved types say of each.

use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeSet, HashMap, HashSet},
    rc::Rc,
    sync::{Arc, Mutex},
};

use serde_json::Value as Json;

use super::{
    Data, Hints, Kind, Layout, Pointer, Word, compiler_made,
    evidence::Evidence,
    initialiser::{self, Walk},
    table,
};
use crate::{
    annotations::{self, AnnotationSet},
    function_index::FunctionIndex,
    onecall::Session,
    quick_refs::{QuickRefs, RefKind, ReferenceSource as _, Row},
    types::{
        builtin::Platform,
        c::Resolver as _,
        layout::size_align,
        model::{Abi, DefKind, Ty, TypeDef},
        store::{self, Resolvers},
    },
};

/// References to one object read.
const MAX_REFERENCES: usize = 1 << 12;
/// Functions whose code is read for the count of one table.
const MAX_FUNCTIONS: usize = 8;
/// Typedefs followed.
const MAX_TYPEDEFS: usize = 16;

/// A saved type for the records of a table.
#[derive(Clone)]
pub(crate) struct RecordType {
    pub name: String,
    pub def: TypeDef,
    pub size: u64,
}

/// A place of the code that stores in data or takes its address.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Ref {
    pub target: u64,
    pub source: u64,
    pub function: u32,
    pub stores: bool,
}

/// One table, or why its records are not certain.
pub(crate) struct Found {
    /// The address asked about or named by the code.
    pub address: u64,
    pub layout: Result<Layout, String>,
    pub record_type: Option<RecordType>,
    /// Places in it that functions store to as the program runs: the offset
    /// from the table's start and the function.
    pub stores: Vec<(u64, u64)>,
}

/// The tables of one image.
pub(crate) struct Reader {
    pub data: Arc<Data>,
    pub index: Arc<FunctionIndex>,
    refs: Arc<QuickRefs>,
    pub annotated: Option<Arc<AnnotationSet>>,
    first: OnceCell<HashSet<u64>>,
    zero_filled: OnceCell<Vec<Ref>>,
    /// Import slots and the ordinals of their names.
    slots: OnceCell<HashMap<u64, usize>>,
    walks: RefCell<HashMap<u64, Rc<Walk>>>,
    evidence: RefCell<HashMap<u32, Rc<Evidence>>>,
}

/// The data of the images read last, for a process that answers many calls.
static KEPT: Mutex<Vec<(String, String, Arc<Data>)>> = Mutex::new(Vec::new());
const MAX_KEPT: usize = 2;

impl Reader {
    /// `None` where the image's tables are not read (another format) or its
    /// reference index is not there yet.
    pub fn new(session: &Session<'_>) -> Option<Self> {
        let index = session.functions(0, 2).ok()?.ok()?;
        let key = (
            format!("{}\n{}", session.root.display(), session.binary_id),
            index.index_id().to_owned(),
        );
        let kept = KEPT.lock().ok().and_then(|kept| {
            kept.iter()
                .find(|entry| (&entry.0, &entry.1) == (&key.0, &key.1))
                .map(|entry| Arc::clone(&entry.2))
        });
        let data = match kept {
            Some(data) => data,
            None => {
                let (snapshot, image) = session.image().ok()?.as_ref().ok()?;
                // Before the reference index, which costs a pass over the code.
                if !super::is_read(image) {
                    return None;
                }
                let data = Arc::new(Data::new(session.root, snapshot, image, &index)?);
                if let Ok(mut kept) = KEPT.lock() {
                    kept.insert(0, (key.0, key.1, Arc::clone(&data)));
                    kept.truncate(MAX_KEPT);
                }
                data
            }
        };
        let refs = session
            .references(&index, 1, 2, &|_| Json::Null)
            .ok()?
            .ok()?;
        Some(Self {
            data,
            index,
            refs,
            annotated: annotations::load(session.root, session.binary_id).ok(),
            first: OnceCell::new(),
            zero_filled: OnceCell::new(),
            slots: OnceCell::new(),
            walks: RefCell::default(),
            evidence: RefCell::default(),
        })
    }

    fn evidence_of(&self, function: u32) -> Rc<Evidence> {
        if let Some(known) = self.evidence.borrow().get(&function) {
            return Rc::clone(known);
        }
        let place = self.index.function(function as usize);
        let read = Rc::new(Evidence::read(&self.data, place.address, place.end));
        self.evidence
            .borrow_mut()
            .insert(function, Rc::clone(&read));
        read
    }

    fn initialisers(&self) -> &HashSet<u64> {
        self.first
            .get_or_init(|| initialiser::initialisers(&self.data, &self.index, &self.refs))
    }

    /// What the initialisers' code names of the data the file holds no bytes
    /// of: the reference index has no rows for it.
    fn zero_filled(&self) -> &[Ref] {
        self.zero_filled.get_or_init(|| {
            let mut out: Vec<Ref> = self
                .initialisers()
                .iter()
                .filter_map(|entry| self.index.at_entry(*entry))
                .flat_map(|function| {
                    initialiser::named_places(&self.data, function.address, function.end)
                        .into_iter()
                        .filter(|place| !self.data.in_file(place.0))
                        .map(move |(target, source, stores)| Ref {
                            target,
                            source,
                            function: function.ordinal as u32,
                            stores,
                        })
                })
                .collect();
            out.sort_unstable_by_key(|place| (place.target, place.source));
            out
        })
    }

    /// Where the code stores in `[start, end)` or takes an address in it,
    /// through the global offset table too. For data the file holds no
    /// bytes of, only what the initialisers do is known. `None` where there
    /// are too many.
    fn named_in(&self, start: u64, end: u64) -> Option<Vec<Ref>> {
        let (total, rows) = self.refs.references_to(start, end, 0, MAX_REFERENCES);
        if total > rows.len() {
            return None;
        }
        let mut out: Vec<Ref> = Vec::new();
        let mut push = |row: &Row, target: u64, stores: bool| {
            if let Some(function) = row.function {
                out.push(Ref {
                    target,
                    source: row.source,
                    function,
                    stores,
                });
            }
        };
        for row in &rows {
            match row.kind {
                RefKind::DataWrite | RefKind::DataReadWrite => push(row, row.target, true),
                RefKind::DataAddress | RefKind::ImmediateAddress => push(row, row.target, false),
                _ => {}
            }
        }
        for slot in self.data.slots_to(&(start..end)) {
            for row in self.refs.references_to(slot, slot + 8, 0, MAX_REFERENCES).1 {
                push(&row, start, false);
            }
        }
        if !self.data.in_file(end - 1) {
            let zero = self.zero_filled();
            let first = zero.partition_point(|place| place.target < start);
            out.extend(
                zero[first..]
                    .iter()
                    .take_while(|place| place.target < end)
                    .take(MAX_REFERENCES),
            );
        }
        out.sort_unstable_by_key(|place| (place.target, place.source));
        out.dedup();
        Some(out)
    }

    /// Put in what a static initialiser stores: see [`super::Fill`].
    pub(super) fn fill(&self, start: u64, words: &mut [Word]) -> Result<Option<u64>, String> {
        let end = start + 8 * words.len() as u64;
        if !self.data.writable(start) {
            return Ok(None);
        }
        let named = self
            .named_in(start, end)
            .ok_or("too many places in the code name it to tell what is stored")?;
        // The initialisers that name it, by the first place each names, and
        // whether each stores there by address.
        let mut by: Vec<(u32, bool)> = Vec::new();
        for place in &named {
            let entry = self.index.function(place.function as usize).address;
            if !self.initialisers().contains(&entry) {
                continue;
            }
            match by.iter_mut().find(|known| known.0 == place.function) {
                Some(known) => known.1 |= place.stores,
                None => by.push((place.function, place.stores)),
            }
        }
        if self.data.object_at(start).is_some() && by.iter().filter(|by| by.1).count() > 1 {
            return Err("more than one static initialiser stores in it".to_owned());
        }
        let Some(&(function, stores)) = by.iter().find(|by| by.1).or(by.first()) else {
            return Ok(None);
        };
        let entry = self.index.function(function as usize).address;
        let walk = Rc::clone(self.walks.borrow_mut().entry(entry).or_insert_with(|| {
            Rc::new(initialiser::walk(&self.data, entry, &|address| {
                let slots = self.slots.get_or_init(|| self.index.import_slots());
                initialiser::import_name(&self.data, &self.index, slots, address)
            }))
        }));
        match walk.fill(&self.data, &named, function, start, words) {
            Some(true) => Ok(Some(entry)),
            Some(false) if !stores => Ok(None),
            _ => Err(format!(
                "the static initialiser at {entry:#x} stores in it, and its code does not show all it stores"
            )),
        }
    }

    /// The type a saved type gives the records of the object at `start`.
    fn saved_type(&self, start: u64) -> Option<RecordType> {
        let set = self.annotated.as_deref()?;
        let entry = set.get(store::GLOBAL, &annotations::address_key(start))?;
        let value = store::unpack(&entry.value);
        let ty = store::ty_from_json(&value["type"]).ok()?;
        self.record_type(&ty)
    }

    /// A saved or built-in struct of this name.
    pub fn named_type(&self, name: &str) -> Option<RecordType> {
        let name = name.trim().trim_start_matches("struct ").trim();
        [DefKind::Struct, DefKind::Typedef]
            .into_iter()
            .find_map(|kind| {
                self.record_type(&Ty::Named {
                    kind,
                    name: name.to_owned(),
                })
            })
    }

    fn record_type(&self, ty: &Ty) -> Option<RecordType> {
        self.with_types(|abi, types| {
            let mut ty = ty.clone();
            for _ in 0..MAX_TYPEDEFS {
                ty = match ty {
                    Ty::Qualified { ty, .. } => *ty,
                    Ty::Array { of, .. } => *of,
                    Ty::Named {
                        kind: DefKind::Typedef,
                        name,
                    } => types.lookup(DefKind::Typedef, &name)?.target?,
                    Ty::Named {
                        kind: DefKind::Struct,
                        ref name,
                    } => {
                        let def = types.lookup(DefKind::Struct, name)?;
                        let size = size_align(&ty, abi, types)?.0;
                        return (size != 0).then(|| RecordType {
                            name: name.clone(),
                            def,
                            size,
                        });
                    }
                    _ => return None,
                };
            }
            None
        })
        .flatten()
    }

    pub fn with_types<T>(&self, task: impl FnOnce(&Abi, &Resolvers<'_>) -> T) -> Option<T> {
        let set = self.annotated.as_deref()?;
        let (abi, platform): (Abi, Platform) = store::config_of(set).or_else(|| {
            store::abi_for(
                &self.data.image.info.format,
                &self.data.image.info.architecture,
            )
        })?;
        let types = Resolvers::new(set, &abi, platform);
        Some(task(&abi, &types))
    }

    /// The table at `address`. The code of `function`, where one is given,
    /// is read before that of others that name it; `asked` adds to what the
    /// code says.
    pub fn at(&self, address: u64, function: Option<u32>, asked: &Hints) -> Found {
        let start = self
            .data
            .object_at(address)
            .map_or(address, |object| object.start);
        let record_type = self.saved_type(start);
        let mut hints = asked.clone();
        if hints.record.is_none()
            && let Some(ty) = &record_type
        {
            hints.record = Some((ty.size, format!("the saved type {}", ty.name)));
        }
        let mut functions: Vec<u32> = function.into_iter().collect();
        let mut layout = Err(String::new());
        for others in [false, true] {
            if others {
                functions = self.functions_naming(address, function);
            }
            for function in functions.drain(..) {
                let evidence = self.evidence_of(function);
                let said = evidence.hints(address);
                // The code that names it, not that of others, steps by its
                // records.
                if evidence.taken.contains(&address) {
                    hints.steps.extend(said.steps);
                }
                hints.counts.extend(said.counts);
            }
            hints.counts.sort();
            hints.counts.dedup();
            layout = table(
                &self.data,
                address,
                &hints,
                &|address| self.starts(address),
                &|from, to, record| self.cut(from, to, record),
                &|start, words| self.fill(start, words),
            );
            if layout.as_ref().is_ok_and(|layout| layout.proven) {
                break;
            }
        }
        let stores = match &layout {
            Ok(layout) => self.run_time_stores(layout),
            Err(_) => Vec::new(),
        };
        Found {
            address,
            layout,
            record_type,
            stores,
        }
    }

    /// Whether something else is known to start at `address`.
    fn starts(&self, address: u64) -> bool {
        self.data.starts(address)
            || self.data.region_end(address).is_none()
            || self
                .refs
                .references_to(address, address + 1, 0, 1)
                .1
                .iter()
                .any(|row| !matches!(row.kind, RefKind::DataPointer))
    }

    /// Whether a name, or an address the code takes, lies in `[from, to)`
    /// and not a multiple of `record` from `from`.
    fn cut(&self, from: u64, to: u64, record: u64) -> bool {
        let off = |address: u64| !(address - from).is_multiple_of(record);
        self.refs
            .references_to(from, to, 0, MAX_REFERENCES)
            .1
            .iter()
            .any(|row| row.kind == RefKind::DataAddress && off(row.target))
            || (from..to)
                .step_by(8)
                .any(|address| off(address) && self.data.starts(address))
    }

    /// The next place after `address` that something names, within `most`
    /// bytes.
    pub fn next_start(&self, address: u64, most: u64) -> u64 {
        let end = self
            .data
            .region_end(address)
            .unwrap_or(address)
            .min(address.saturating_add(most));
        let named = (address + 1..end).find(|at| self.data.starts(*at));
        let referred = self
            .refs
            .references_to(address + 1, end, 0, 64)
            .1
            .iter()
            .filter(|row| !matches!(row.kind, RefKind::DataPointer))
            .map(|row| row.target)
            .min();
        [named, referred].into_iter().flatten().min().unwrap_or(end)
    }

    fn functions_naming(&self, address: u64, besides: Option<u32>) -> Vec<u32> {
        let mut out = BTreeSet::new();
        let mut places = vec![address];
        places.extend(self.data.slots_to(&(address..address + 1)));
        for place in places {
            for row in self.refs.references_to(place, place + 1, 0, 256).1 {
                if out.len() < MAX_FUNCTIONS
                    && let Some(function) = row.function
                    && Some(function) != besides
                {
                    out.insert(function);
                }
            }
        }
        out.into_iter().collect()
    }

    /// Where functions other than the initialiser store in the table.
    fn run_time_stores(&self, layout: &Layout) -> Vec<(u64, u64)> {
        let end = layout.start + 8 * layout.words.len() as u64;
        let mut out: Vec<(u64, u64)> = self
            .named_in(layout.start, end)
            .unwrap_or_default()
            .into_iter()
            .filter(|place| place.stores)
            .filter_map(|place| {
                let function = self.index.function(place.function as usize).address;
                (Some(function) != layout.filled_by)
                    .then_some((place.target - layout.start, function))
            })
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    }

    /// The data addresses the function takes that may be tables: not text,
    /// not a table the compiler made.
    pub fn named_by(&self, function: u32) -> Vec<(u64, bool)> {
        let evidence = self.evidence_of(function);
        let mut out = Vec::new();
        let mut objects = HashSet::new();
        for &address in &evidence.taken {
            if !address.is_multiple_of(8)
                || matches!(
                    self.data.kind(&Pointer::To(address)),
                    Kind::Text | Kind::ShortText | Kind::Code
                )
                || self
                    .data
                    .name_of(address)
                    .is_some_and(|(name, _)| compiler_made(name))
            {
                continue;
            }
            let start = self
                .data
                .object_at(address)
                .map_or(address, |object| object.start);
            if objects.insert(start) {
                out.push((address, evidence.counted(address)));
            }
        }
        out
    }

    /// The function's name as the answers print it.
    pub fn function_name(&self, address: u64) -> Option<String> {
        if let Some(name) = self
            .annotated
            .as_deref()
            .and_then(|set| set.function_name(address))
        {
            return Some(name.to_owned());
        }
        let function = self.index.at_entry(address)?;
        let name = self.index.function_name(&function)?;
        Some(crate::decompile::callees::display_name(
            name.name,
            &self.index.header.format,
        ))
    }

    /// The place's name, and the offset into it.
    pub fn place(&self, address: u64) -> String {
        if let Some(name) = self
            .annotated
            .as_deref()
            .and_then(|set| set.global_name(address))
        {
            return name.to_owned();
        }
        match self.data.name_of(address) {
            Some((name, offset)) => {
                let name = crate::decompile::callees::display_name(name, &self.index.header.format);
                if offset == 0 {
                    name
                } else {
                    format!("{name}+{offset:#x}")
                }
            }
            None => format!("{address:#x}"),
        }
    }
}
