//! Which code writes a piece of data, as a help to the reader.
//!
//! Data the program cannot write has the values of the file. For all other
//! data no search proves that: other images, threads and code the index does
//! not know may write it. So its values are only said to be those in the
//! file, with the functions found to write it: every function that names the
//! data, or a place that holds its address, is walked ([`super::flow`]) and
//! so is what it calls with that address.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    ops::Range,
    rc::Rc,
};

use iced_x86::{Decoder, DecoderOptions, Register};

use super::{
    Pointer,
    evidence::{Callee, code_bytes},
    flow::{self, Returned, Taint, To, Watched},
    initialiser,
    lookup::Reader,
};
use crate::{
    function_index::{Containing, Function},
    quick_refs::{RefKind, ReferenceSource as _},
};

/// References to one place read.
const MAX_REFERENCES: usize = 1 << 12;
/// Functions that name one table, and pieces of code walked for it.
const MAX_ROOTS: usize = 256;
const MAX_WALKS: usize = 1024;
/// Places that hold its address, and rounds of finding more of them.
const MAX_HOLDERS: usize = 256;
const MAX_ROUNDS: usize = 8;
/// Bytes before a slot in which what holds it may start, without a symbol.
const MAX_LEAD: u64 = 256;
/// Bytes before a table that code may take the address of to index it.
const MAX_NEAR: u64 = 64;
/// Bytes of one function read.
const MAX_CODE: u64 = 1 << 20;
/// Bytes of data without a symbol read for functions it points to.
const MAX_DATA: u64 = 4096;

/// What the file says of the values of a piece of data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Values {
    /// The program cannot write them.
    Constant,
    /// They are those in the file; the program may change them.
    InFile {
        writers: Vec<Writer>,
        /// Bytes that code stores to by their address at start-up.
        filled: Vec<Range<u64>>,
        /// Why not all code that names it was read.
        cut: Option<&'static str>,
    },
    /// Why the file does not hold them.
    Missing(String),
}

/// A function that writes the data or may.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Writer {
    pub function: u64,
    /// It may run before the program's own code.
    pub at_start: bool,
    pub does: &'static str,
}

pub(crate) const STORES: &str = "stores in it";
const MAY_STORE: &str = "stores where its address may lead";
const LETS_STORE: &str = "hands its address to code that may store in it";
const HANDS_ON: &str = "may hand its address to code that is not followed";
const KEEPS: &str = "may store its address where it is not followed";
const RETURNS: &str = "hands on its address, and not all its callers are known";
const CUT: &str = "names it and could not be read to its end";

/// Imports that neither write what they are given nor hand it on.
fn only_reads(name: &str) -> bool {
    matches!(
        name.split('@').next().unwrap_or(name),
        "strlen"
            | "strcmp"
            | "strncmp"
            | "strcasecmp"
            | "strncasecmp"
            | "_stricmp"
            | "_strnicmp"
            | "strchr"
            | "strrchr"
            | "strstr"
            | "memcmp"
            | "memchr"
            | "puts"
            | "free"
            | "_ZdlPv"
            | "_ZdlPvm"
            | "atexit"
            | "__cxa_atexit"
            | "__cxa_finalize"
    )
}

impl Reader {
    /// What a call or jump to `address`, or through the slot there, reaches.
    pub(super) fn callee(&self, address: u64) -> Callee {
        let through = |slot: u64| {
            let bound = self.data.in_got(slot) || !self.data.writable(slot);
            match self.data.word(slot).and_then(|word| word.pointer) {
                Some(Pointer::To(target)) if bound && !self.data.is_data(target) => {
                    Callee::Own(target)
                }
                Some(Pointer::Import(name, 0)) if bound && !name.is_empty() => Callee::Import(name),
                _ => Callee::Unknown,
            }
        };
        let slots = self.slots.get_or_init(|| self.index.import_slots());
        if self.data.is_data(address) {
            return match slots.get(&address) {
                Some(name) => Callee::Import(self.index.name(*name).name.to_owned()),
                None => through(address),
            };
        }
        if let Some(name) = initialiser::import_name(&self.data, &self.index, slots, address) {
            return Callee::Import(name);
        }
        if self.data.in_stubs(address)
            && let Some(code) = code_bytes(&self.data, address, 16)
        {
            return Decoder::with_ip(64, &code, address, DecoderOptions::NONE)
                .iter()
                .find(|one| one.is_jmp_near_indirect() && one.is_ip_rel_memory_operand())
                .map_or(Callee::Unknown, |one| through(one.ip_rel_memory_address()));
        }
        Callee::Own(address)
    }

    /// The code from `address` to the end of its function.
    fn code_at(&self, address: u64) -> Option<(Function, u64)> {
        match self.index.containing(address) {
            Containing::Inside(function) if function.end > address => {
                let end = function.end;
                Some((function, end))
            }
            _ => None,
        }
    }

    /// What starts at or before `slot` and holds it.
    fn holder(&self, slot: u64) -> Range<u64> {
        if self.data.in_got(slot) {
            return slot..slot + 8;
        }
        if let Some(object) = self.data.object_at(slot) {
            return object;
        }
        let from = slot.saturating_sub(MAX_LEAD);
        let taken = self
            .refs
            .references_to(from, slot, 0, MAX_REFERENCES)
            .1
            .iter()
            .filter(|row| matches!(row.kind, RefKind::DataAddress | RefKind::ImmediateAddress))
            .map(|row| row.target)
            .max();
        let pointed = self
            .data
            .pointers_to(&(from..slot))
            .last()
            .map(|pointer| pointer.0);
        taken.max(pointed).unwrap_or(slot)..slot + 8
    }

    /// The places the code reaches from the image's own address with an
    /// offset (as MSVC indexes static arrays), and the functions, sorted.
    fn based(&self) -> &[(u64, u32)] {
        self.based.get_or_init(|| {
            let mut out = Vec::new();
            if self.data.image.info.format != "pe" {
                return out;
            }
            let base = self.data.image.base_and_tls().0;
            let functions: BTreeSet<u32> = self
                .refs
                .references_to(base, base + 1, 0, 1 << 20)
                .1
                .iter()
                .filter_map(|row| row.function)
                .collect();
            for ordinal in functions {
                let function = self.index.function(ordinal as usize);
                let length = function.end.saturating_sub(function.address).min(MAX_CODE);
                let Some(code) = code_bytes(&self.data, function.address, length) else {
                    continue;
                };
                for one in &mut Decoder::with_ip(64, &code, function.address, DecoderOptions::NONE)
                {
                    let offset = one.memory_displacement64();
                    if one.memory_base() != Register::None
                        && !one.is_ip_rel_memory_operand()
                        && offset >= 0x1000
                        && self.data.is_data(base.wrapping_add(offset))
                    {
                        out.push((base + offset, ordinal));
                    }
                }
            }
            out.sort_unstable();
            out.dedup();
            out
        })
    }

    /// Everything that may run before the program's own code: what the
    /// initialisers call, take the address of, or name data with the address
    /// of. `None` where the initialisers are not known.
    fn at_start(&self) -> Option<&HashSet<u32>> {
        self.at_start
            .get_or_init(|| {
                let first = self.initialisers();
                if first.is_empty() && self.data.image.info.format == "pe" {
                    return None;
                }
                let mut functions = HashSet::new();
                let mut data = HashSet::new();
                let mut code: Vec<u64> = first.iter().copied().collect();
                let mut places: Vec<u64> = Vec::new();
                let mut seen: HashSet<u64> = HashSet::new();
                loop {
                    if let Some(address) = code.pop() {
                        let address = match self.callee(address) {
                            Callee::Own(address) => address,
                            _ => continue,
                        };
                        let Some((function, _)) = self.code_at(address) else {
                            continue;
                        };
                        if !functions.insert(function.ordinal as u32) {
                            continue;
                        }
                        for row in self.refs.references_from(function.ordinal as u32) {
                            // Asked about once: most are named many times.
                            if !seen.insert(row.target) {
                                continue;
                            }
                            if self.data.is_data(row.target) {
                                places.push(row.target);
                            } else {
                                code.push(row.target);
                            }
                        }
                    } else if let Some(place) = places.pop() {
                        let object = if self.data.in_got(place) {
                            place..place + 8
                        } else {
                            self.data
                                .object_at(place)
                                .unwrap_or_else(|| place..self.next_start(place, MAX_DATA))
                        };
                        if !data.insert(object.start) {
                            continue;
                        }
                        let start = object.start.next_multiple_of(8);
                        let end = (object.end & !7).min(start + super::MAX_TABLE_BYTES);
                        if start >= end || !self.data.in_file(start) {
                            continue;
                        }
                        for word in self.data.words(start..end).into_iter().flatten() {
                            match word.pointer {
                                Some(Pointer::To(to)) if !seen.insert(to) => {}
                                Some(Pointer::To(to)) if self.data.is_data(to) => places.push(to),
                                Some(Pointer::To(to)) => code.push(to),
                                _ => {}
                            }
                        }
                    } else {
                        return Some(functions);
                    }
                }
            })
            .as_ref()
    }

    /// What is known of the bytes of `range`.
    pub(crate) fn values(&self, range: &Range<u64>) -> Rc<Values> {
        if let Some(known) = self.values.borrow().get(&(range.start, range.end)) {
            return Rc::clone(known);
        }
        let found = Rc::new(self.search(range));
        self.values
            .borrow_mut()
            .insert((range.start, range.end), Rc::clone(&found));
        found
    }

    fn search(&self, range: &Range<u64>) -> Values {
        let last = range.end.saturating_sub(1).max(range.start);
        if !self.data.in_this_file(last) {
            let by = self
                .zero_filled()
                .iter()
                .find(|place| range.contains(&place.target))
                .map(|place| self.index.function(place.function as usize).address);
            return Values::Missing(match by {
                Some(by) => format!(
                    "the file holds no bytes of it: it is filled at run time, and the static initialiser at {by:#x} names it"
                ),
                None => "the file holds no bytes of it: it is filled at run time".to_owned(),
            });
        }
        if !self.data.writable(range.start) && !self.data.writable(last) {
            return Values::Constant;
        }
        let mut writers = Vec::new();
        let mut filled = Vec::new();
        let found = match self.writers(range) {
            Ok(found) => found,
            Err(cut) => {
                return Values::InFile {
                    writers,
                    filled,
                    cut: Some(cut),
                };
            }
        };
        for (function, does) in found.writers {
            writers.push(Writer {
                function,
                at_start: self.runs_first(function),
                does,
            });
        }
        for (function, places) in found.stores {
            let at_start = self.runs_first(function);
            // A store at a fixed place leaves the rest as it was.
            if at_start {
                filled.extend(places);
            }
            writers.retain(|writer| writer.function != function);
            writers.push(Writer {
                function,
                at_start,
                does: STORES,
            });
        }
        for function in found.open {
            if writers.iter().all(|writer| writer.function != function) {
                writers.push(Writer {
                    function,
                    at_start: false,
                    does: RETURNS,
                });
            }
        }
        // Those that store first, and of them those that run first.
        writers.sort_by_key(|writer| (writer.does != STORES, !writer.at_start, writer.function));
        Values::InFile {
            writers,
            filled,
            cut: None,
        }
    }

    /// Whether the function is one of those start-up code reaches.
    fn runs_first(&self, function: u64) -> bool {
        let ordinal = self.index.at_entry(function).map(|one| one.ordinal as u32);
        matches!((self.at_start(), ordinal), (Some(first), Some(ordinal)) if first.contains(&ordinal))
    }

    /// The functions whose code may write `range` or hand on its address.
    fn writers(&self, range: &Range<u64>) -> Result<Writers, &'static str> {
        const MANY: &str = "more code names it than is searched";
        const NO_FUNCTION: &str = "code in no known function names it";
        let mut holders: Vec<Range<u64>> = Vec::new();
        let mut returning: BTreeMap<u64, Returned> = BTreeMap::new();
        for _ in 0..MAX_ROUNDS {
            // What points to it, and to that, and so on.
            let mut at = 0;
            let mut asked = vec![range.clone()];
            asked.extend(holders.iter().cloned());
            while at < asked.len() {
                for (_, slot) in self.data.pointers_to(&asked[at].clone()) {
                    let holder = self.holder(*slot);
                    if !holders.contains(&holder) {
                        holders.push(holder.clone());
                        asked.push(holder);
                    }
                    if holders.len() > MAX_HOLDERS {
                        return Err(MANY);
                    }
                }
                at += 1;
            }
            let mut roots: BTreeSet<u32> = BTreeSet::new();
            let mut add = |start: u64, end: u64| -> Result<(), &'static str> {
                let (total, rows) = self.refs.references_to(start, end, 0, MAX_REFERENCES);
                if total > rows.len() {
                    return Err(MANY);
                }
                for row in rows {
                    if row.kind != RefKind::DataPointer {
                        roots.insert(row.function.ok_or(NO_FUNCTION)?);
                    }
                }
                Ok(())
            };
            add(range.start, range.end)?;
            for holder in &holders {
                add(holder.start, holder.end)?;
            }
            // Just outside of it, where nothing else is.
            let mut near = Vec::new();
            let before = range.start.saturating_sub(MAX_NEAR)..range.start;
            let mut rows = self
                .refs
                .references_to(before.start, before.end, 0, MAX_REFERENCES)
                .1;
            rows.extend(
                self.refs
                    .references_to(range.end, range.end + 1, 0, MAX_REFERENCES)
                    .1,
            );
            for row in rows {
                if row.kind == RefKind::DataAddress && !self.data.starts(row.target) {
                    near.push(row.target);
                    roots.insert(row.function.ok_or(NO_FUNCTION)?);
                }
            }
            let based = self.based();
            let first =
                based.partition_point(|place| place.0 < range.start - MAX_NEAR.min(range.start));
            for (_, function) in based[first..]
                .iter()
                .take_while(|place| place.0 < range.end)
            {
                roots.insert(*function);
            }
            let mut open = BTreeSet::new();
            for function in returning.keys() {
                let mut called = false;
                for row in self
                    .refs
                    .references_to(*function, function + 1, 0, MAX_REFERENCES)
                    .1
                {
                    match row.kind {
                        RefKind::Call | RefKind::Jump | RefKind::ConditionalBranch => {
                            called = true;
                            roots.insert(row.function.ok_or(NO_FUNCTION)?);
                        }
                        RefKind::SelfJump => {}
                        _ => {
                            open.insert(*function);
                        }
                    }
                }
                // Through the stubs of the global offset table.
                for (_, slot) in self.data.pointers_to(&(*function..function + 1)) {
                    if !self.data.in_got(*slot) {
                        open.insert(*function);
                        continue;
                    }
                    for row in self
                        .refs
                        .references_to(*slot, slot + 8, 0, MAX_REFERENCES)
                        .1
                    {
                        if !self.data.in_stubs(row.source) {
                            roots.insert(row.function.ok_or(NO_FUNCTION)?);
                            called = true;
                            continue;
                        }
                        let stub = row.source & !15;
                        for row in self
                            .refs
                            .references_to(stub, stub + 16, 0, MAX_REFERENCES)
                            .1
                        {
                            if !self.data.in_stubs(row.source) {
                                roots.insert(row.function.ok_or(NO_FUNCTION)?);
                                called = true;
                            }
                        }
                    }
                }
                if !called {
                    open.insert(*function);
                }
            }
            if roots.len() > MAX_ROOTS {
                return Err(MANY);
            }
            let watched = Watched {
                data: range.clone(),
                holders: holders.clone(),
                slots: (self.data.pointers_to(range).iter())
                    .map(|(_, slot)| *slot)
                    .filter(|slot| self.data.in_got(*slot))
                    .collect(),
                near,
                image_base: self.data.image.base_and_tls().0,
                fixed: self.data.fixed(),
            };
            let mut out = Writers {
                open,
                ..Writers::default()
            };
            let (mut more, mut walks) = (false, 0);
            for root in roots {
                let function = self.index.function(root as usize);
                let found = self.follow(&watched, &function, &returning, &mut walks);
                if walks > MAX_WALKS {
                    return Err(MANY);
                }
                if let Some(does) = found.does {
                    out.writers.insert(function.address, does);
                }
                if !found.stores.is_empty() {
                    out.stores.insert(function.address, found.stores);
                }
                if found.returns != Returned::default() {
                    let known = returning.entry(function.address).or_default();
                    let all = Returned {
                        to: known.to || found.returns.to,
                        holder: known.holder || found.returns.holder,
                    };
                    more |= *known != all;
                    *known = all;
                }
                for place in found.kept_at {
                    if !self.data.is_data(place) {
                        out.writers.entry(function.address).or_insert(KEEPS);
                        continue;
                    }
                    let holder = self.holder(place);
                    if !holders.contains(&holder) {
                        holders.push(holder);
                        more = true;
                    }
                }
            }
            if !more {
                return Ok(out);
            }
        }
        Err(MANY)
    }

    /// What `root` and the code it hands an address in the data to do.
    fn follow(
        &self,
        watched: &Watched,
        root: &Function,
        returning: &BTreeMap<u64, Returned>,
        walks: &mut usize,
    ) -> Followed {
        let windows = self.data.image.info.format == "pe";
        let returns = |target: u64| {
            if returning.is_empty() {
                return Returned::default();
            }
            match self.callee(target) {
                Callee::Own(target) => returning.get(&target).copied().unwrap_or_default(),
                _ => Returned::default(),
            }
        };
        let mut out = Followed::default();
        let mut seen: HashSet<(u64, Taint)> = HashSet::new();
        let mut work = vec![(root.address, Taint::default())];
        while let Some((address, taint)) = work.pop() {
            if !seen.insert((address, taint)) {
                continue;
            }
            *walks += 1;
            if *walks > MAX_WALKS {
                return out;
            }
            let code = self.code_at(address).and_then(|(_, end)| {
                (end - address <= MAX_CODE)
                    .then(|| code_bytes(&self.data, address, end - address))
                    .flatten()
                    .filter(|code| code.len() as u64 == end - address)
            });
            let Some(code) = code else {
                out.does.get_or_insert(HANDS_ON);
                continue;
            };
            let found = flow::walk(&code, address, watched, taint, windows, &returns);
            if found.writes.is_some() {
                // The walk errs towards a store: only one whose address is
                // in the data on every path is said to be one.
                out.does = Some(match (address == root.address, found.sure) {
                    (true, true) => STORES,
                    (true, false) => MAY_STORE,
                    (false, _) => LETS_STORE,
                });
                return out;
            }
            if found.cut {
                out.does.get_or_insert(CUT);
            }
            if found.kept.is_some() {
                out.does.get_or_insert(KEEPS);
            }
            out.returns.to |= found.returns.to;
            out.returns.holder |= found.returns.holder;
            out.stores.extend(found.stores);
            out.kept_at.extend(found.kept_at);
            for (to, taint) in found.handed {
                let to = match to {
                    To::Address(address) => self.callee(address),
                    To::Unknown => Callee::Unknown,
                };
                match to {
                    Callee::Own(address) => work.push((address, taint)),
                    Callee::Import(name) if only_reads(&name) => {}
                    _ => {
                        out.does.get_or_insert(HANDS_ON);
                    }
                }
            }
        }
        out
    }
}

/// What the code that names a piece of data does with it.
#[derive(Default)]
struct Writers {
    writers: BTreeMap<u64, &'static str>,
    /// Bytes stored to by their address, by function.
    stores: BTreeMap<u64, Vec<Range<u64>>>,
    open: BTreeSet<u64>,
}

#[derive(Default)]
struct Followed {
    does: Option<&'static str>,
    stores: Vec<Range<u64>>,
    returns: Returned,
    kept_at: Vec<u64>,
}
