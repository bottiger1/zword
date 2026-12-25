//! `zword vtables`: every vtable of the class model with all its slots, one
//! tab separated line per slot. The tables, slots and names are those
//! `zword class` shows ([`super::tools::read_class`]).

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    fs::OpenOptions,
    io::{self, BufWriter, Write},
    path::PathBuf,
};

use anyhow::{Context, Result, anyhow, ensure};
use serde_json::{Value, json};

use super::{
    ClassModel, Data, Extent, Groups, SlotTarget, Source, Starts, Symbols, UNREAD_NAME, Vtable,
    demangle, evidence, extent,
    itanium::{self, pure_routine},
    tools,
};
use crate::{
    function_index::{FunctionIndex, MAX_NAME_BYTES},
    image::Image,
    onecall::{Session, hex},
    quick_refs::RefKind,
};

/// The first line.
pub const HEADER: &str = "class\ttable\tsubobject_offset\tslot\tslot_offset\tkind\tfunction\tname\t\
    name_source\tdefined_by\tsource\tentry\ttable_end";

#[derive(clap::Args, Debug, Clone)]
pub struct VtablesArgs {
    /// Only tables of classes whose name contains this text
    /// (case-insensitive).
    #[arg(long)]
    pub query: Option<String>,
    /// Write the lines to this new file instead of printing them. The reply
    /// then gives the counts.
    #[arg(long)]
    pub out: Option<PathBuf>,
    /// List also what may be an array of function addresses and no vtable:
    /// code keeps its address, but not at the start of an object (source
    /// `pointer_store`), and the function addresses behind a table whose end
    /// is not certain (entry `possible`).
    #[arg(long)]
    pub inferred: bool,
}

impl VtablesArgs {
    /// What can be refused before any work.
    pub fn check(&self) -> Result<()> {
        if let Some(query) = &self.query {
            ensure!(query.len() <= 1024, "query must be at most 1024 bytes");
        }
        if let Some(path) = &self.out {
            ensure!(
                path.symlink_metadata().is_err(),
                "--out writes a new file; {} exists",
                path.display()
            );
        }
        Ok(())
    }
}

/// Lines written.
#[derive(Default)]
struct Counts {
    tables: usize,
    slots: usize,
    /// Tables the model has without one slot: they have no line.
    without_slots: usize,
    /// Tables whose slots were read up to [`super::MAX_SLOTS`].
    cut: usize,
    /// Tables after zeros that may be slots.
    open: usize,
    /// Tables followed by zeros that may be slots.
    zeros: usize,
    /// Tables followed by a word bound to a symbol of an unknown kind.
    bound: usize,
    /// Tables that end where the image's data could not be read.
    unreadable: usize,
    /// Tables of which no slot was read.
    no_slot_read: usize,
    /// Slots whose symbol was not read.
    unread: usize,
    /// Slots whose function's name was not read to its end.
    cut_names: usize,
    /// Tables that may be arrays, not listed.
    doubtful: usize,
    /// Those in a section that the program can write.
    writable: usize,
    /// Tables whose end is not certain, and the function addresses there.
    unsure: usize,
    possible: usize,
}

/// A table to write.
struct Listed {
    class: String,
    /// The position in the model, for a table it has.
    position: Option<usize>,
    table: Vtable,
    extent: Extent,
    source: &'static str,
    /// The function addresses behind the last slot, where the end of the
    /// table is not certain ([`evidence::possible_slots`]).
    possible: Vec<SlotTarget>,
    /// The end is not certain: also where the last slots may be part of the
    /// data that follows.
    unsure: bool,
}

/// What tells whether a table can end where its function addresses end.
struct Ends<'a> {
    image: &'a Image,
    data: &'a Data,
    starts: &'a Starts,
    /// The tables listed.
    begins: &'a BTreeSet<u64>,
    /// Words behind functions that code or data refers to.
    used: HashSet<u64>,
    /// The type information that was read: typeinfo objects, complete object
    /// locators.
    typeinfo: HashSet<u64>,
    /// Tables have the Itanium header.
    headers: bool,
}

impl Ends<'_> {
    /// Whether something is known to begin at the word behind the slots: the
    /// header of a table, type information, data that is named, a text in
    /// use, or nothing up to the end of the section. Any other word can be
    /// the second one of a structure that starts with a function, also when
    /// something refers to it: a list can link its elements by their second
    /// member.
    fn certain(&self, table: &Vtable) -> bool {
        let limit = self.starts.limit(self.image, table.address);
        let end = table.address.saturating_add(8 * table.slots.len() as u64);
        if self.typeinfo.contains(&end)
            || self.starts.named(end)
            || end < limit && self.used.contains(&end) && self.text(end)
        {
            return true;
        }
        let number = |at: u64| !self.data.relocated(at) && self.data.raw64(at).is_some();
        let mut zeros = true;
        for at in (0..=super::MAX_SLOTS as u64).map(|word| end.saturating_add(8 * word)) {
            if at >= limit {
                return zeros;
            }
            if self.headers {
                // Offsets, the offset to the top and the typeinfo.
                if self.begins.contains(&at.saturating_add(16)) {
                    return true;
                }
            } else if self.begins.contains(&at.saturating_add(8)) {
                return zeros || at == end;
            }
            zeros &= self.data.raw64(at) == Some(0);
            // Nothing refers to the numbers of a header.
            if self.used.contains(&at) || !number(at) || !self.headers && !zeros {
                return false;
            }
        }
        false
    }

    /// Whether a text of some length begins at a word: most tables of a
    /// Microsoft image have one behind them. A small number looks like a
    /// text of three characters at most.
    fn text(&self, address: u64) -> bool {
        !self.data.relocated(address)
            && self.data.raw64(address).is_some_and(|word| {
                word.to_le_bytes()
                    .iter()
                    .take_while(|&&byte| byte != 0)
                    .try_fold(0, |length, byte| {
                        matches!(byte, b' '..=b'~' | b'\t' | b'\n' | b'\r').then_some(length + 1)
                    })
                    .is_some_and(|length| length >= 4)
            })
    }
}

/// The tables in address order, those of the model and those only their
/// symbols, an imported typeinfo or the code that stores them tell of.
struct Tables {
    listed: Vec<Listed>,
    /// What may be an array of functions.
    doubtful: Vec<Listed>,
    /// Names of the functions slots are bound to, by slot: the function
    /// index leaves out long ones.
    bound: HashMap<u64, String>,
    /// The names of functions that are longer than the function index
    /// keeps, and the functions whose name was not read to its end.
    long: HashMap<u64, String>,
    cut: HashSet<u64>,
    read_only: evidence::ReadOnly,
    /// A symbol states the size of every table listed.
    sized: bool,
    /// Tables listed from their first function: zeros before it may be
    /// slots.
    open: HashSet<u64>,
    reasons: Vec<String>,
}

/// A text as one field: no tab, line end or other control character, and
/// not the `#` of a comment line first.
fn field(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        match c {
            '\\' => out.push_str("\\\\"),
            '#' if at == 0 => out.push_str("\\#"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                out.extend(c.escape_default());
            }
            c => out.push(c),
        }
    }
    out
}

/// The class whose member each function is, by the function's symbol: only
/// where all its symbols name one class.
fn members(model: &ClassModel) -> HashMap<u64, Option<usize>> {
    let mut found: HashMap<u64, Option<usize>> = HashMap::new();
    for (class, entry) in model.classes.iter().enumerate() {
        let symbols = entry
            .constructors
            .iter()
            .chain(&entry.destructors)
            .filter(|(_, source)| *source == Source::Symbol)
            .map(|(address, _)| *address)
            .chain(entry.methods.iter().map(|(address, _)| *address));
        for address in symbols {
            found
                .entry(address)
                .and_modify(|known| {
                    if *known != Some(class) {
                        *known = None;
                    }
                })
                .or_insert(Some(class));
        }
    }
    found
}

/// `class` and its bases, directly or not.
pub(super) fn with_bases(model: &ClassModel, class: usize) -> BTreeSet<usize> {
    let mut seen = BTreeSet::from([class]);
    let mut work = vec![class];
    while let Some(next) = work.pop() {
        for base in &model.classes[next].bases {
            if let Some(base) = base.class
                && seen.insert(base)
            {
                work.push(base);
            }
        }
    }
    seen
}

/// Every table of the image.
fn tables(
    session: &Session<'_>,
    index: &FunctionIndex,
    model: &ClassModel,
    refs: &crate::quick_refs::QuickRefs,
) -> Result<Tables> {
    let image = match session.image()? {
        Ok((_, image)) => image,
        Err(message) => return Err(anyhow!("no vtables were written: {message}")),
    };
    let data = Data::read(image, tools::loader(session, image));
    let symbols = Symbols::read(index, model.format == "macho");
    let groups = Groups::read(image);
    let mut reasons = Vec::new();
    let mut names: Vec<(u64, u64, String)> = Vec::new();
    let mut long_groups: Vec<(u64, u64)> = Vec::new();
    // A sized symbol names each group of an image without type information.
    let read = image.elf_vtable_symbols(super::MAX_OBJECTS, &mut |start, size, name| {
        match std::str::from_utf8(name) {
            Ok(name) if name.len() <= super::MAX_NAME_BYTES => {
                names.push((start, size, name.to_owned()));
            }
            _ => long_groups.push((start, start.saturating_add(size))),
        }
    });
    if !groups.complete || read.is_err() {
        reasons.push("the symbols of the vtables were not all read".to_owned());
    }
    // Tables whose typeinfo another module has.
    let mut extra = Vec::new();
    let mut rejected = BTreeSet::new();
    if model.format == "elf" {
        let mut scratch = ClassModel::empty(image);
        let rest = itanium::read(image, &data, &symbols, &groups, &mut scratch);
        extra = rest.extra;
        rejected = rest.rejected;
    }
    let known: BTreeSet<u64> = model
        .vtables
        .iter()
        .filter(|table| table.source != Source::VtableStore)
        .map(|table| table.address)
        .chain(extra.iter().map(|extra| extra.table.address))
        .collect();
    extra.retain(|extra| !model.by_address.contains_key(&extra.table.address));
    let used = std::cell::OnceCell::new();
    let referenced = |address: u64| {
        let used: &HashSet<u64> = used.get_or_init(|| {
            let code = (0..refs.len())
                .map(|at| refs.row(at))
                .filter(|row| matches!(row.kind, RefKind::DataAddress | RefKind::ImmediateAddress))
                .map(|row| row.target);
            data.words()
                .filter_map(|word| data.pointer(word))
                .chain(code)
                .filter(|&target| groups.end_of(target).is_some())
                .collect()
        });
        used.contains(&address)
    };
    // A table of its own, a counted one or other data starts at an address
    // in use, whatever precedes it.
    // The words behind functions, too: whether something begins there.
    let end_word = |address: u64| {
        address.is_multiple_of(8)
            && address
                .checked_sub(8)
                .is_some_and(|before| evidence::function_word(&data, before))
    };
    let wanted = |address: u64| {
        address.is_multiple_of(8)
            && (evidence::function_word(&data, address) || data.raw64(address) == Some(0))
    };
    let mut starts = Starts::read(image, &data, &symbols, Some(refs), &wanted);
    let uses = evidence::code_uses(image, index, refs, data.loader.is_some(), &|address| {
        wanted(address) || end_word(address)
    });
    starts.add(
        uses.words
            .iter()
            .copied()
            .filter(|&address| wanted(address)),
    );
    if !uses.complete {
        reasons.push(
            "not all code was read for the addresses it uses: slots of other data after a table \
             may be listed"
                .into(),
        );
    }
    for extra in &mut extra {
        starts.end_table(image, groups.end_of(extra.table.address), &mut extra.table);
    }
    let (mut by_symbol, mut unread) = itanium::symbol_tables(&data, &names, &known, &referenced);
    unread.extend(
        long_groups
            .into_iter()
            .filter(|&(start, end)| known.range(start..=end).next().is_none())
            .map(|(start, _)| start),
    );
    let covered = evidence::Covered::new(
        model
            .vtables
            .iter()
            .filter(|table| table.source != Source::VtableStore)
            .chain(extra.iter().chain(&by_symbol).map(|extra| &extra.table)),
        model.format != "pe",
    );
    unread.extend(itanium::unlisted_groups(&data, &groups, &|word| {
        covered.holds(word)
    }));
    let unread_groups = unread.len();
    let sections = evidence::ReadOnly::of(image);
    let rejected = rejected
        .into_iter()
        .filter(|&word| {
            groups.end_of(word).is_none() && sections.holds(word) && !covered.holds(word)
        })
        .count();
    if rejected > 0 {
        reasons.push(format!(
            "{rejected} typeinfo addresses with what may be the header of a table before a table \
             that was not read"
        ));
    }
    let mut open: HashSet<u64> = by_symbol
        .iter()
        .filter(|extra| extra.open)
        .map(|extra| extra.table.address)
        .collect();
    if unread_groups > 0 {
        reasons.push(format!(
            "{unread_groups} symbols of vtables name data that was not all read as tables"
        ));
    }
    let without_rtti = !by_symbol.is_empty();
    extra.append(&mut by_symbol);
    let stores = evidence::tables(
        image, &data, &symbols, &groups, &covered, &starts, index, refs, model,
    );
    open.extend(&stores.open);
    if stores.empty > 0 {
        reasons.push(format!(
            "{} addresses that may be those of tables have no function there that was read",
            stores.empty
        ));
    }
    let mut listed: Vec<Listed> = model
        .vtables
        .iter()
        .enumerate()
        .filter(|(_, table)| table.source != Source::VtableStore)
        .map(|(position, table)| Listed {
            class: table.class_name(model).into_owned(),
            position: Some(position),
            table: table.clone(),
            extent: extent(image, &groups, table),
            source: tools::source_name(table.source),
            possible: Vec::new(),
            unsure: false,
        })
        .collect();
    listed.extend(extra.into_iter().map(|extra| Listed {
        class: extra.class,
        position: None,
        extent: extent(image, &groups, &extra.table),
        source: tools::source_name(extra.table.source),
        table: extra.table,
        possible: Vec::new(),
        unsure: false,
    }));
    if listed.is_empty() {
        reasons.push(
            "no RTTI and no symbol of a vtable was found: only tables whose address code stores \
             into an object are listed, and others may be missing"
                .into(),
        );
    } else if without_rtti || !stores.tables.is_empty() {
        reasons.push(
            "some tables have no RTTI: others that no symbol or code told of may be missing".into(),
        );
    }
    // Where the loader moves the image, tables have relocations and are not in
    // such data.
    let unread = data.loader.is_none()
        && image
            .named_data_section_ranges()
            .iter()
            .any(|(name, start, end)| {
                (name.starts_with(".rodata") || name.starts_with(".data.rel.ro"))
                    && end - start >= 24
                    && !data.contains(*start)
            });
    if unread {
        reasons.push(
            "read-only data that shares a segment with the code was not read: tables in it are \
             missing"
                .into(),
        );
    }
    if image.laid_out_object() {
        reasons.push(
            "a relocatable object: tables that the linker completes may be missing or short".into(),
        );
    }
    if stores.unfollowed {
        reasons.push(
            "not all code that refers to tables of functions was followed: tables without RTTI \
             may be missing"
                .into(),
        );
    }
    let stored = |table: Vtable, source: &'static str| Listed {
        class: table.class_name(model).into_owned(),
        position: model.by_address.get(&table.address).copied(),
        extent: extent(image, &groups, &table),
        source,
        table,
        possible: Vec::new(),
        unsure: false,
    };
    listed.extend(
        stores
            .tables
            .into_iter()
            .map(|table| stored(table, "vtable_store")),
    );
    listed.sort_by_key(|listed| listed.table.address);
    listed.dedup_by_key(|listed| listed.table.address);
    let mut doubtful = stores
        .doubtful
        .into_iter()
        .map(|table| stored(table, "pointer_store"))
        .collect::<Vec<_>>();
    let begins: BTreeSet<u64> = listed.iter().map(|listed| listed.table.address).collect();
    let ends = Ends {
        image,
        data: &data,
        starts: &starts,
        begins: &begins,
        used: uses
            .words
            .iter()
            .copied()
            .chain(data.pointers(&end_word))
            .collect(),
        typeinfo: model
            .classes
            .iter()
            .filter_map(|class| class.type_info)
            .chain(
                listed
                    .iter()
                    .filter(|listed| listed.table.source == Source::MsvcRtti)
                    .filter_map(|listed| listed.table.header),
            )
            .collect(),
        headers: model.format != "pe",
    };
    for listed in listed.iter_mut().chain(&mut doubtful) {
        let table = &mut listed.table;
        // The class model does not know all addresses that code uses.
        starts.end_table(image, groups.end_of(table.address), table);
        listed.possible = evidence::possible_slots(image, &data, &starts, &groups, &begins, table);
        // Zeros there may be slots as they may elsewhere, but for the header
        // of a table that is listed.
        let after = table.address.saturating_add(8 * table.slots.len() as u64);
        if listed.possible.is_empty()
            && model.format != "pe"
            && evidence::ends_at_use(table)
            && !starts.named(after)
            && !begins.contains(&after)
            && !begins.contains(&after.saturating_add(16))
            && after < starts.limit(image, table.address)
            && data.raw64(after) == Some(0)
            && !data.relocated(after)
        {
            table.end = "zero_words";
        }
        let counted = (0..=2).any(|before| {
            uses.indexed
                .contains(&table.address.wrapping_sub(8 * before))
        });
        listed.unsure = !listed.possible.is_empty()
            || groups.end_of(table.address).is_none()
                // The one slot each Microsoft table has is no other data.
                && table.slots.len() > usize::from(table.source == Source::MsvcRtti)
                && (counted
                    || (matches!(table.end, "non_code_word" | "zero_words")
                        || evidence::ends_at_use(table))
                        && !ends.certain(table));
    }
    // The function index keeps the first bytes of a longer name.
    let indexed = |function: u64| {
        let function = index.at_entry(function)?;
        let name = index.function_name(&function)?;
        name.inferred_from.is_none().then_some(name.name)
    };
    let mut cut: HashMap<u64, &str> = HashMap::new();
    for listed in listed.iter().chain(&doubtful) {
        for target in listed.table.slots.iter().chain(&listed.possible) {
            if let SlotTarget::Code(function) = target
                && let Some(name) = indexed(*function)
                && name.len() + 4 > MAX_NAME_BYTES
            {
                cut.insert(*function, name);
            }
        }
    }
    let long = if cut.is_empty() {
        HashMap::new()
    } else {
        image
            .elf_full_names(&cut, super::MAX_NAME_BYTES, super::MAX_LONG_NAMES)
            .unwrap_or_default()
    };
    let cut: HashSet<u64> = cut
        .into_keys()
        .filter(|function| !long.contains_key(function))
        .collect();
    let mut bound = HashMap::new();
    for listed in &listed {
        for (slot, target) in listed.table.slots.iter().enumerate() {
            let at = listed.table.address + 8 * slot as u64;
            if let SlotTarget::Code(function) = target
                && data.defined.get(&at) == Some(function)
                && let Some(name) = data.bound(at)
                && name != UNREAD_NAME
                && (cut.contains(function)
                    || index
                        .at_entry(*function)
                        .is_none_or(|function| index.function_name(&function).is_none()))
            {
                bound.insert(at, name.to_owned());
            }
        }
    }
    Ok(Tables {
        read_only: sections,
        sized: model.format == "elf"
            && groups.complete
            && !listed.is_empty()
            && listed
                .iter()
                .all(|listed| listed.extent.group_end.is_some()),
        listed,
        doubtful,
        bound,
        long,
        cut,
        open,
        reasons,
    })
}

fn write_tables(
    out: &mut dyn Write,
    index: &FunctionIndex,
    model: &ClassModel,
    tables: &Tables,
    args: &VtablesArgs,
    stated: &super::present::StatedNames<'_, '_>,
) -> io::Result<Counts> {
    let macho = model.format == "macho";
    let needle = args.query.as_deref().map(str::to_lowercase);
    let members = members(model);
    let mut counts = Counts::default();
    writeln!(out, "{HEADER}")?;
    let mut rows: Vec<(&Listed, bool)> = tables
        .listed
        .iter()
        .map(|listed| (listed, false))
        .chain(tables.doubtful.iter().map(|listed| (listed, true)))
        .collect();
    rows.sort_by_key(|(listed, _)| listed.table.address);
    for (listed, doubtful) in rows {
        let table = &listed.table;
        if let Some(needle) = &needle {
            let raw = table
                .class
                .and_then(|class| model.classes[class].raw_name.as_deref());
            if !listed.class.to_lowercase().contains(needle)
                && !raw.is_some_and(|raw| raw.to_lowercase().contains(needle))
            {
                continue;
            }
        }
        if doubtful && !args.inferred {
            counts.doubtful += 1;
            counts.writable += usize::from(!tables.read_only.holds(table.address));
            continue;
        }
        counts.unreadable += usize::from(table.end == "unreadable");
        let unsure = listed.unsure;
        counts.unsure += usize::from(unsure);
        counts.possible += listed.possible.len();
        if table.slots.is_empty() && (listed.possible.is_empty() || !args.inferred) {
            counts.without_slots += 1;
            // Whether it has none is certain where a header or other data
            // follows its own header.
            match table.end {
                "zero_words" => counts.zeros += 1,
                "bound_word" => counts.bound += 1,
                "next_table" | "symbol_end" | "non_code_word"
                    if table.source != Source::MsvcRtti => {}
                _ if unsure => {}
                _ => counts.no_slot_read += 1,
            }
            continue;
        }
        let open = tables.open.contains(&table.address);
        counts.open += usize::from(open);
        counts.tables += 1;
        let class_text = field(&listed.class);
        let address = hex(table.address);
        let bases = table.class.map(|class| with_bases(model, class));
        let extent = listed.extent;
        // The symbol of the group states the end when the slots reach it,
        // or when the next table's header inside the group ends them.
        let after = table.address.saturating_add(8 * table.slots.len() as u64);
        let end = if table.end == "slot_bound" {
            counts.cut += 1;
            "cut"
        } else if unsure {
            "unsure"
        } else if extent
            .group_end
            .is_some_and(|end| after == end || after < end && table.end == "next_table")
        {
            "observed"
        } else {
            counts.zeros += usize::from(table.end == "zero_words");
            counts.bound += usize::from(table.end == "bound_word");
            "inferred"
        };
        let more: &[SlotTarget] = if args.inferred { &listed.possible } else { &[] };
        for (slot, target) in table.slots.iter().chain(more).enumerate() {
            let certain = slot < table.slots.len();
            let mut function = "-".to_owned();
            let mut defined_by = "-".to_owned();
            let (kind, name, name_source) = match target {
                SlotTarget::Code(address) => {
                    function = hex(*address);
                    if let Some(&Some(class)) = members.get(address)
                        && certain
                        && bases.as_ref().is_some_and(|bases| bases.contains(&class))
                    {
                        defined_by = field(&model.classes[class].name);
                    }
                    let whole = tables
                        .long
                        .get(address)
                        .or_else(|| tables.bound.get(&(table.address + 8 * slot as u64)))
                        .map(|raw| {
                            demangle::itanium_symbol(raw)
                                .map_or_else(|| raw.clone(), |symbol| symbol.text)
                        });
                    let label = whole.or_else(|| {
                        let name = tools::function_label(index, *address, macho)?;
                        Some(if tables.cut.contains(address) {
                            counts.cut_names += 1;
                            format!("{name}...")
                        } else {
                            name
                        })
                    });
                    let own = stated.name(*address);
                    match label {
                        _ if own.is_some() => {
                            let name = own.unwrap_or_default();
                            (routine(&name).unwrap_or("code"), field(&name), "annotation")
                        }
                        Some(name) => (routine(&name).unwrap_or("code"), field(&name), "symbol"),
                        None if !certain => ("code", "-".to_owned(), "-"),
                        None => (
                            "code",
                            field(&match listed.position {
                                Some(position) => model.slot_name(position, slot),
                                None => format!("{}::slot_{slot}", listed.class),
                            }),
                            "inferred",
                        ),
                    }
                }
                SlotTarget::Import(name) if name == UNREAD_NAME => {
                    counts.unread += 1;
                    ("unread", "-".to_owned(), "-")
                }
                SlotTarget::Import(name) => {
                    (routine(name).unwrap_or("import"), field(name), "import")
                }
                SlotTarget::Null => ("null", "-".to_owned(), "-"),
            };
            writeln!(
                out,
                "{class_text}\t{address}\t{}\t{slot}\t{}\t{kind}\t{function}\t{name}\t{name_source}\t\
                 {defined_by}\t{}\t{}\t{end}",
                table.offset,
                hex(8 * slot as u64),
                listed.source,
                if !certain {
                    "possible"
                } else if slot < extent.known && !open {
                    "observed"
                } else {
                    "inferred"
                },
            )?;
            counts.slots += usize::from(certain);
        }
    }
    Ok(counts)
}

/// The kind of a slot that holds the run-time routine of a pure or deleted
/// virtual function.
fn routine(name: &str) -> Option<&'static str> {
    pure_routine(name).then(|| {
        if name.contains("deleted") {
            "deleted"
        } else {
            "pure"
        }
    })
}

/// What no count can tell, for an image whose symbols do not state the sizes
/// of its tables. `zword vtables --help` says it too.
const NOT_SEEN: &str = "no symbol states the size of these tables, so two things cannot be seen or \
                        counted, whatever the status: a table without RTTI that holds only zeros, \
                        and a table without RTTI or other function addresses right after a table, \
                        when no code or data refers to them (they are then listed as inferred \
                        slots of the table before them). A function address stored directly \
                        before a text in use, or a number that reads like one, can be listed as \
                        the last slot of a table, too";

/// `zword vtables`: the lines on standard output, or in `args.out` with a
/// reply that counts them. What a bound left out is said in `# partial:`
/// lines at the end, and on standard error; [`NOT_SEEN`] comes last.
pub fn vtables(session: &Session<'_>, args: &VtablesArgs) -> Result<Value> {
    let unfinished = |answer: Value| {
        anyhow!(
            "no vtables were written: {} ({})",
            answer["message"].as_str().unwrap_or("not finished"),
            answer["status"].as_str().unwrap_or("unknown")
        )
    };
    let (index, model) = match tools::prepared(session, true)? {
        Ok(prepared) => prepared,
        Err(response) => return Err(unfinished(response)),
    };
    ensure!(
        model.unsupported.is_none(),
        "no vtables were written: {}",
        model.unsupported.as_deref().unwrap_or_default()
    );
    let refs = match session.references(&index, 1, 2, &|_| Value::Null)? {
        Ok(refs) => refs,
        Err(response) => return Err(unfinished(response)),
    };
    let tables = tables(session, &index, &model, &refs)?;
    let stated = super::present::StatedNames::all(session);
    let mut reasons = model.partial_reasons.clone();
    reasons.extend(tables.reasons.iter().cloned());
    let coverage = &refs.header.coverage;
    if coverage.row_limit_reached
        || coverage.decode_limit_reached
        || coverage.unreadable_functions > 0
    {
        reasons.push(
            "not all code was read for the addresses it stores: tables without RTTI may be \
             missing"
                .into(),
        );
    }
    let mut write = |out: &mut dyn Write| -> io::Result<Counts> {
        let mut out = BufWriter::new(out);
        let counts = write_tables(&mut out, &index, &model, &tables, args, &stated)?;
        if counts.cut > 0 {
            reasons.push(format!(
                "{} tables have more than the {} slots read",
                counts.cut,
                super::MAX_SLOTS
            ));
        }
        if counts.open > 0 {
            reasons.push(format!(
                "{} tables are listed from their first certain slot: zeros before it may be slots \
                 of theirs",
                counts.open
            ));
        }
        if counts.unreadable > 0 {
            reasons.push(format!(
                "{} tables end where the data could not be read",
                counts.unreadable
            ));
        }
        if counts.no_slot_read > 0 {
            reasons.push(format!(
                "{} tables have no slot that was read",
                counts.no_slot_read
            ));
        }
        if counts.zeros > 0 {
            reasons.push(format!(
                "{} tables are followed by zeros that may be slots of theirs (destructors of an \
                 abstract class) or offsets of the next table",
                counts.zeros
            ));
        }
        if counts.bound > 0 {
            reasons.push(format!(
                "{} tables are followed by a word bound to a symbol that does not say whether it \
                 is a function: slots may be missing",
                counts.bound
            ));
        }
        if counts.unread > 0 {
            reasons.push(format!(
                "{} slots are bound to a symbol that was not read",
                counts.unread
            ));
        }
        if counts.cut_names > 0 {
            reasons.push(format!(
                "{} slots have a name of which only the first {MAX_NAME_BYTES} bytes were read",
                counts.cut_names
            ));
        }
        if counts.unsure > 0 {
            reasons.push(format!(
                "{} tables (table_end unsure) have no certain end: the {} function addresses \
                 behind them may be more of their slots, and the last slots listed may be part \
                 of the data behind them; {}",
                counts.unsure,
                counts.possible,
                if args.inferred {
                    "what is behind has the entry possible"
                } else {
                    "--inferred lists what is behind"
                }
            ));
        }
        if counts.doubtful > 0 {
            reasons.push(format!(
                "{} tables of function addresses were left out ({} of them in sections the \
                 program can write), as nothing says whether they are vtables or arrays: \
                 --inferred lists them",
                counts.doubtful, counts.writable
            ));
        }
        for reason in &reasons {
            writeln!(out, "# partial: {}", field(reason))?;
        }
        if !tables.sized {
            writeln!(out, "# note: {NOT_SEEN}")?;
        }
        out.flush()?;
        Ok(counts)
    };
    let counts = match &args.out {
        Some(path) => {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(path)
                .with_context(|| format!("creating {}", path.display()))?;
            write(&mut file)
                .with_context(|| format!("writing {} (the file is not complete)", path.display()))?
        }
        None => match write(&mut io::stdout().lock()) {
            // The reader has what it wanted (`| head`).
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => return Ok(json!({})),
            written => written.context("writing the vtables")?,
        },
    };
    for reason in &reasons {
        eprintln!("zword vtables: partial: {reason}");
    }
    if !tables.sized {
        eprintln!("zword vtables: {NOT_SEEN}");
    }
    let mut reply = json!({
        "status": if reasons.is_empty() { "complete" } else { "partial" },
        "binary_id": session.binary_id,
        "abi": model.abi,
        "path": args.out,
        "tables": counts.tables,
        "slots": counts.slots,
        "tables_without_slots": counts.without_slots,
    });
    if counts.doubtful > 0 {
        reply["left_out"] = json!(counts.doubtful);
    }
    if counts.unsure > 0 {
        reply["tables_with_unsure_end"] = json!(counts.unsure);
        reply["possible_slots"] = json!(counts.possible);
    }
    if !tables.sized {
        reply["not_seen"] = json!(NOT_SEEN);
    }
    if !reasons.is_empty() {
        reply["partial_reasons"] = json!(reasons);
    }
    let note = if model.classes.is_empty() && counts.tables == 0 && args.query.is_none() {
        Some(tools::NO_RTTI.to_owned())
    } else if counts.tables + counts.without_slots == 0 && args.query.is_some() {
        Some("No table is of a class whose name contains the query.".to_owned())
    } else {
        None
    };
    if let Some(note) = note {
        eprintln!("zword vtables: {note}");
        reply["note"] = json!(note);
    }
    if args.out.is_none() && counts.without_slots > 0 {
        eprintln!(
            "zword vtables: {} tables have no slot and no line",
            counts.without_slots
        );
    }
    Ok(reply)
}

#[cfg(test)]
mod tests {
    use super::field;

    #[test]
    fn a_name_is_one_field_whatever_it_holds() {
        assert_eq!(field("ns::Box<int, 2>"), "ns::Box<int, 2>");
        assert_eq!(field("a\tb\nc\r"), "a\\tb\\nc\\r");
        assert_eq!(field("#x\\y#"), "\\#x\\\\y#");
        assert_eq!(field("\u{1}"), "\\u{1}");
    }
}
