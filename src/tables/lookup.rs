//! The tables of one image: found from a function that names them or from an
//! address, with what the image, its code and the saved types say of each.

use std::{
    cell::{OnceCell, RefCell},
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};

use serde_json::Value as Json;

use super::{
    Data, Hints, Kind, Layout, Pointer, compiler_made,
    evidence::{Evidence, code_bytes},
    initialiser, loops, table,
    writers::Values,
};
use crate::{
    annotations::{self, AnnotationSet},
    function_index::FunctionIndex,
    onecall::Session,
    quick_refs::{QuickRefs, RefKind, ReferenceSource as _},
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
/// Bytes of a function read for its loops.
const MAX_CODE: u64 = 64 * 1024;
/// Tables of one variable read for the record size of another.
const MAX_SIBLINGS: usize = 24;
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
}

/// One table, or why its records are not certain.
pub(crate) struct Found {
    /// The address asked about or named by the code.
    pub address: u64,
    pub layout: Result<Layout, String>,
    pub record_type: Option<RecordType>,
    /// What is known of the values in the file.
    pub values: Rc<Values>,
}

/// The tables of one image.
pub(crate) struct Reader {
    pub data: Arc<Data>,
    pub index: Arc<FunctionIndex>,
    pub(super) refs: Arc<QuickRefs>,
    pub annotated: Option<Arc<AnnotationSet>>,
    first: OnceCell<HashSet<u64>>,
    zero_filled: OnceCell<Vec<Ref>>,
    /// Import slots and the ordinals of their names.
    pub(super) slots: OnceCell<HashMap<u64, usize>>,
    pub(super) based: OnceCell<Vec<(u64, u32)>>,
    pub(super) at_start: OnceCell<Option<HashSet<u32>>>,
    pub(super) values: RefCell<HashMap<(u64, u64), Rc<Values>>>,
    rows: RefCell<HashMap<u64, Rc<Vec<loops::Rows>>>>,
    evidence: RefCell<HashMap<u32, Rc<Evidence>>>,
    /// The record size of the local variables of one name in the instances
    /// of one function template (see [`instance_family`]).
    siblings: RefCell<HashMap<String, Option<(u64, usize)>>>,
}

/// The function template and the variable's name of a symbol that is a
/// local variable of one of its instances: such variables have one type but
/// for what depends on the template's arguments, which the records are
/// checked for. `None` for any other name.
fn instance_family(symbol: &str) -> Option<(&str, &str)> {
    if let Some(rest) = symbol.strip_prefix('?') {
        // `?rows@?1???$list@VA@@@@YAX...`.
        let (variable, rest) = rest.split_once('@')?;
        let (_, template) = rest.split_once("??$")?;
        let (function, _) = template.split_once('@')?;
        return (!variable.is_empty() && !function.is_empty()).then_some((function, variable));
    }
    // `_ZZ4listI1AEvvE4rows`, `_ZZN2ns4listI1AEEvvE4rows`.
    let body = symbol.strip_prefix("_ZZ")?;
    let mut at = body.find(|letter: char| letter.is_ascii_digit())?;
    if !matches!(&body[..at], "" | "N" | "L" | "NK") {
        return None;
    }
    loop {
        let digits = body[at..]
            .find(|letter: char| !letter.is_ascii_digit())
            .filter(|digits| *digits > 0)?;
        let length: usize = body[at..at + digits].parse().ok()?;
        at = at.checked_add(digits)?.checked_add(length)?;
        match body.as_bytes().get(at)? {
            b'I' => break,
            b'0'..=b'9' => {}
            _ => return None,
        }
    }
    let function = body.get(..at)?;
    // The variable's own name behind the last end of the function's.
    let (end, _) = body.match_indices('E').rfind(|(end, _)| {
        let name = &body[end + 1..];
        let digits = name.len() - name.trim_start_matches(|l: char| l.is_ascii_digit()).len();
        digits > 0 && name[..digits].parse() == Ok(name.len() - digits)
    })?;
    (end > at).then_some((function, &body[end + 1..]))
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
            based: OnceCell::new(),
            at_start: OnceCell::new(),
            values: RefCell::default(),
            rows: RefCell::default(),
            evidence: RefCell::default(),
            siblings: RefCell::default(),
        })
    }

    fn evidence_of(&self, function: u32) -> Rc<Evidence> {
        if let Some(known) = self.evidence.borrow().get(&function) {
            return Rc::clone(known);
        }
        let place = self.index.function(function as usize);
        let read = Rc::new(Evidence::read(
            &self.data,
            place.address,
            place.end,
            &|address| self.callee(address),
            &|entry| self.rows_of(entry),
        ));
        self.evidence
            .borrow_mut()
            .insert(function, Rc::clone(&read));
        read
    }

    /// The parameters of the function at `entry` that are an array and the
    /// number of its rows.
    fn rows_of(&self, entry: u64) -> Rc<Vec<loops::Rows>> {
        if let Some(known) = self.rows.borrow().get(&entry) {
            return Rc::clone(known);
        }
        let rows = self
            .index
            .at_entry(entry)
            .and_then(|function| {
                let length = function.end.checked_sub(entry)?;
                if length > MAX_CODE {
                    return None;
                }
                code_bytes(&self.data, entry, length)
            })
            .map(|code| loops::rows(&code, entry, self.data.image.info.format == "pe"))
            .unwrap_or_default();
        let rows = Rc::new(rows);
        self.rows.borrow_mut().insert(entry, Rc::clone(&rows));
        rows
    }

    pub(super) fn initialisers(&self) -> &HashSet<u64> {
        self.first
            .get_or_init(|| initialiser::initialisers(&self.data, &self.index, &self.refs))
    }

    /// What the initialisers' code names of the data the file holds no bytes
    /// of: the reference index has no rows for it.
    pub(super) fn zero_filled(&self) -> &[Ref] {
        self.zero_filled.get_or_init(|| {
            let mut out: Vec<Ref> = self
                .initialisers()
                .iter()
                .filter_map(|entry| self.index.at_entry(*entry))
                .flat_map(|function| {
                    initialiser::named_places(&self.data, function.address, function.end)
                        .into_iter()
                        .filter(|place| !self.data.in_file(place.0))
                        .map(move |(target, source, _)| Ref {
                            target,
                            source,
                            function: function.ordinal as u32,
                        })
                })
                .collect();
            out.sort_unstable_by_key(|place| (place.target, place.source));
            out
        })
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
        let found = self.alone(address, function, asked);
        if found.layout.as_ref().is_ok_and(|layout| layout.proven)
            || asked.record.is_some()
            || asked.asked.is_some()
            || found.record_type.is_some()
            || matches!(*found.values, Values::Missing(_))
        {
            return found;
        }
        let start = self
            .data
            .object_at(address)
            .map_or(address, |object| object.start);
        let Some((record, tables)) = self.record_of_siblings(start) else {
            return found;
        };
        // A size that only fits is a guess: groups of records fit too.
        if found
            .layout
            .as_ref()
            .is_ok_and(|layout| layout.record <= record || !layout.record.is_multiple_of(record))
        {
            return found;
        }
        let mut hints = asked.clone();
        let said = format!(
            "likely: the record size of {tables} other tables of the same variable in other instances of its function template"
        );
        hints.record = Some((record, said));
        let mut other = self.alone(address, function, &hints);
        match &mut other.layout {
            Ok(layout) if super::columns_agree(&self.data, &layout.words, record) => {
                layout.proven = false;
                other
            }
            _ => found,
        }
    }

    /// The record size of the tables that are the same local variable as the
    /// one at `start`, in other instances of one function template, and how
    /// many have it. `None` where fewer than three tell theirs or one tells
    /// another that is no multiple.
    fn record_of_siblings(&self, start: u64) -> Option<(u64, usize)> {
        let family = instance_family(self.data.name_of(start).filter(|name| name.1 == 0)?.0)?;
        let key = format!("{} {}", family.0, family.1);
        if let Some(known) = self.siblings.borrow().get(&key) {
            return *known;
        }
        // While they are read none is asked for its own siblings.
        self.siblings.borrow_mut().insert(key.clone(), None);
        let mut records: BTreeMap<u64, usize> = BTreeMap::new();
        for address in self
            .data
            .named(&|name| instance_family(name) == Some(family))
            .filter(|address| *address != start)
            .take(MAX_SIBLINGS)
        {
            if let Ok(layout) = self.alone(address, None, &Hints::default()).layout {
                *records.entry(layout.record).or_default() += 1;
            }
        }
        let known = records.first_key_value().and_then(|(record, count)| {
            (*count >= 3 && records.keys().all(|other| other.is_multiple_of(*record)))
                .then_some((*record, *count))
        });
        self.siblings.borrow_mut().insert(key, known);
        known
    }

    fn alone(&self, address: u64, function: Option<u32>, asked: &Hints) -> Found {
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
        // Data the file has no bytes of reads as zero, which says nothing.
        if !self.data.in_this_file(start) && self.data.is_data(start) {
            let range = self.object(start).unwrap_or(start..start + 8);
            let values = self.values(&range);
            if let Values::Missing(reason) = &*values {
                return Found {
                    address,
                    layout: Err(reason.clone()),
                    record_type,
                    values,
                };
            }
        }
        for others in [false, true] {
            if others {
                functions = self.functions_naming(
                    &self.object(start).unwrap_or(address..address + 1),
                    function,
                );
            }
            for function in functions.drain(..) {
                let evidence = self.evidence_of(function);
                let said = evidence.hints(address);
                hints.counts.extend(said.counts);
                hints.numbers.extend(said.numbers);
                if let Some(object) = self.object(start) {
                    hints.inside.extend(evidence.inside(&object));
                }
            }
            hints.counts.sort();
            hints.counts.dedup();
            hints.numbers.sort_unstable();
            hints.numbers.dedup();
            layout = table(
                &self.data,
                address,
                &hints,
                &|address| self.starts(address),
                &|from, to, record| self.cut(from, to, record),
            );
            if layout.as_ref().is_ok_and(|layout| layout.proven) {
                break;
            }
        }
        let values = match &layout {
            Ok(layout) => {
                self.values(&(layout.start..layout.start + 8 * layout.words.len() as u64))
            }
            Err(_) => Rc::new(Values::Constant),
        };
        // A pointer the loader puts there in a way not read here.
        let unread = layout.as_ref().is_ok_and(|layout| {
            layout.words.iter().any(
                |word| matches!(&word.pointer, Some(Pointer::Import(name, _)) if name.is_empty()),
            )
        });
        let values = if unread && *values == Values::Constant {
            Rc::new(Values::InFile {
                writers: Vec::new(),
                filled: Vec::new(),
                cut: None,
            })
        } else {
            values
        };
        match (&*values, &mut layout) {
            (Values::Missing(reason), _) => layout = Err(reason.clone()),
            (Values::InFile { filled, .. }, Ok(layout)) => {
                super::mark(layout.start, &mut layout.words, filled);
            }
            _ => {}
        }
        Found {
            address,
            layout,
            record_type,
            values,
        }
    }

    /// Whether something else is known to start at `address`.
    pub(super) fn starts(&self, address: u64) -> bool {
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
        let named = self.data.first_start(address + 1..end);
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

    /// Whether the function's code gives a number with the address.
    pub fn is_counted(&self, function: u32, address: u64) -> bool {
        self.evidence_of(function).counted(address)
    }

    /// The object that starts at or holds `address`, where a symbol gives it.
    pub fn object(&self, address: u64) -> Option<Range<u64>> {
        self.data.object_at(address)
    }

    /// Whether the data at `address`, which is in no file, is named by a
    /// function that runs at start-up.
    pub fn filled_at_start(&self, address: u64) -> bool {
        let range = self.object(address).unwrap_or(address..address + 8);
        !self.data.in_file(range.start)
            && self
                .zero_filled()
                .iter()
                .any(|place| range.contains(&place.target))
    }

    fn functions_naming(&self, range: &Range<u64>, besides: Option<u32>) -> Vec<u32> {
        let mut out = BTreeSet::new();
        let mut places = vec![range.clone()];
        places.extend(
            self.data
                .slots_to(range)
                .into_iter()
                .map(|slot| slot..slot + 1),
        );
        for place in places {
            for row in self.refs.references_to(place.start, place.end, 0, 256).1 {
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

#[cfg(test)]
mod tests {
    use super::instance_family;

    #[test]
    fn a_local_variable_of_a_template_instance_has_a_family() {
        assert_eq!(
            instance_family("_ZZ4listI1AEvPT_E4rows"),
            Some(("4list", "4rows"))
        );
        assert_eq!(
            instance_family("_ZZ4listI1AEvPT_E4rows"),
            instance_family("_ZZ4listIN2ns1BEEvPT_E4rows")
        );
        assert_ne!(
            instance_family("_ZZ4listI1AEvPT_E4rows"),
            instance_family("_ZZ4listI1AEvPT_E5other")
        );
        assert_ne!(
            instance_family("_ZZ4listI1AEvPT_E4rows"),
            instance_family("_ZZ5list2I1AEvPT_E4rows")
        );
        assert_eq!(
            instance_family("?rows@?1???$list@VA@@@@YAXPEAVA@@@Z@4PAUrow@@A"),
            Some(("list", "rows"))
        );
        for other in ["rows", "_ZZ4listvE4rows", "_ZL4rows", "?rows@@3PAHA", "_ZZ"] {
            assert_eq!(instance_family(other), None, "{other}");
        }
    }
}
