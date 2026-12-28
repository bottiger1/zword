//! The exception tables of a build's functions as content that does not
//! depend on where the code or the tables were linked, and their
//! comparison. Two functions with the same instructions still differ when
//! an exception thrown by one of their calls goes elsewhere: to a handler
//! of another type, to a cleanup, out of the function or to
//! `std::terminate`.
//!
//! A table is read as what holds for each call of the function (see
//! [`crate::handled_code`]): how a table writes its rows, which it merges
//! and which offsets it counts from say nothing. Code a table names is its
//! place among the instructions of the function that holds it, and types
//! are their names.

use std::collections::{BTreeSet, HashMap};

use super::{
    features::{Decoded, Features, Flow, Hash, MAX_RELATIVE_RELOCATIONS, mapped_bytes},
    matcher::{Pair, change, unproven},
};
use crate::{
    handled_code::{
        CATCH, CATCH_ALL, HandledCode, SPECIFICATION, State, Step, TERMINATES as TERMINATE,
    },
    image::Image,
    lsda::{CallSiteTable, Clause, Entry},
};

/// Bytes of a stored row.
pub(super) const ROW_BYTES: usize = 40;
const UNREAD: u32 = 1;

/// What a function's exception table says; the default says nothing.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Exceptions {
    /// The function's ordinal.
    pub ordinal: u32,
    /// It could not be read: nothing below is known.
    pub unread: bool,
    /// What holds for each call in order, and for each instruction where a
    /// hardware exception is handled too.
    pub calls: u64,
    /// What holds for each instruction, where only a landing pad says: no
    /// other instruction than a call throws, unless the code was compiled
    /// for that, which the table does not say.
    pub instructions: u64,
    /// The handlers and the types they take alone.
    pub handlers: u64,
    /// Functions the table names, in [`Features::exception_targets`].
    pub target_start: u32,
    pub target_count: u32,
}

impl Exceptions {
    pub fn from_row(row: &[u8]) -> Self {
        let word = |at: usize| u32::from_le_bytes(row[at..at + 4].try_into().unwrap());
        let long = |at: usize| u64::from_le_bytes(row[at..at + 8].try_into().unwrap());
        Self {
            ordinal: word(0),
            unread: word(4) & UNREAD != 0,
            calls: long(8),
            instructions: long(16),
            handlers: long(24),
            target_start: word(32),
            target_count: word(36),
        }
    }

    /// What to tell the functions of one build apart by, none where the
    /// table is not read.
    pub fn key(&self) -> Option<u64> {
        let mut hash = Hash::new(b'E');
        hash.u64(self.calls);
        hash.u64(self.instructions);
        (!self.unread).then(|| hash.finish())
    }

    fn write(&self, rows: &mut Vec<u8>) {
        for word in [self.ordinal, u32::from(self.unread) * UNREAD] {
            rows.extend_from_slice(&word.to_le_bytes());
        }
        for long in [self.calls, self.instructions, self.handlers] {
            rows.extend_from_slice(&long.to_le_bytes());
        }
        for word in [self.target_start, self.target_count] {
            rows.extend_from_slice(&word.to_le_bytes());
        }
    }
}

/// Whether this image's exception tables are of a kind that is read. Those
/// of another one that has them are not compared, which the diff says.
pub(super) fn are_read(image: &Image) -> bool {
    image.info.architecture == "x86_64" && matches!(image.info.format.as_str(), "elf" | "pe")
}

/// The stored rows of the functions whose table says something or cannot
/// be read, and the functions they name. `extents` are the functions'
/// (start, end) in the order of the index, which is by address; `unread`
/// the code whose tables an ELF image's index does not lead to.
pub(super) fn rows(
    image: &Image,
    extents: &[(u64, u64)],
    unread: &[(u64, u64)],
    decode: &mut dyn FnMut(usize) -> Decoded,
) -> (Vec<u8>, Vec<u8>) {
    if !are_read(image) {
        return Default::default();
    }
    const AT_ONCE: usize = 1024;
    let mut found = (Vec::new(), Vec::new());
    let mut elf = Elf::default();
    let mut held = None;
    for (chunk, part) in extents.chunks(AT_ONCE).enumerate() {
        let read: Vec<Result<Option<HandledCode>, String>> = if image.info.format == "elf" {
            part.iter()
                .map(|extent| elf.handled_code(image, *extent, unread))
                .collect()
        } else {
            let addresses: Vec<u64> = part.iter().map(|extent| extent.0).collect();
            let name = |descriptor| type_name(image, descriptor);
            image
                .pe_x64_handled_code(&addresses, &name)
                .unwrap_or_else(|reason| part.iter().map(|_| Err(reason.to_owned())).collect())
        };
        for (at, read) in read.into_iter().enumerate() {
            let ordinal = chunk * AT_ONCE + at;
            let mut targets = Vec::new();
            let exceptions = match read {
                Ok(None) => continue,
                Ok(Some(code)) => {
                    let mut place = Places {
                        extents,
                        ordinal,
                        own: Vec::new(),
                        held: &mut held,
                        decode,
                        targets: &mut targets,
                    };
                    match content(&code, &mut place) {
                        Some(None) => continue,
                        Some(Some(exceptions)) => exceptions,
                        None => Exceptions {
                            unread: true,
                            ..Exceptions::default()
                        },
                    }
                }
                Err(_) => Exceptions {
                    unread: true,
                    ..Exceptions::default()
                },
            };
            if exceptions.unread {
                targets.clear();
            }
            Exceptions {
                ordinal: ordinal as u32,
                target_start: (found.1.len() / 4) as u32,
                target_count: targets.len() as u32,
                ..exceptions
            }
            .write(&mut found.0);
            for target in targets {
                found.1.extend_from_slice(&target.to_le_bytes());
            }
        }
    }
    found
}

/// Where the code a table names lies.
struct Places<'a> {
    extents: &'a [(u64, u64)],
    ordinal: usize,
    /// The addresses of the function's own instructions.
    own: Vec<u64>,
    /// Those of the last other function asked for.
    held: &'a mut Option<(usize, Vec<u64>)>,
    decode: &'a mut dyn FnMut(usize) -> Decoded,
    targets: &'a mut Vec<u32>,
}

impl Places<'_> {
    /// Code by the instruction it starts with, in this function or in the
    /// one of [`Exceptions::target_start`] that holds it.
    fn hash(&mut self, address: u64, hash: &mut Hash) -> Option<()> {
        let (start, end) = self.extents[self.ordinal];
        if (start..end).contains(&address) {
            hash.byte(b'h');
            hash.u32(self.own.partition_point(|at| *at < address) as u32);
            return Some(());
        }
        let at = self.extents.partition_point(|extent| extent.0 <= address);
        let holder = at.checked_sub(1)?;
        let (start, end) = self.extents[holder];
        if address >= end && address != start {
            return None;
        }
        let number = holder as u32;
        let known = self.targets.iter().position(|target| *target == number);
        let place = known.unwrap_or_else(|| {
            self.targets.push(number);
            self.targets.len() - 1
        });
        hash.byte(b'o');
        hash.u32(place as u32);
        if address == start {
            hash.u32(0);
            return Some(());
        }
        if self.held.as_ref().is_none_or(|(held, _)| *held != holder) {
            let decoded = (self.decode)(holder);
            let addresses = decoded.instructions.iter().map(|row| row.address);
            *self.held = Some((holder, addresses.collect()));
        }
        let (_, addresses) = self.held.as_ref()?;
        hash.u32(addresses.partition_point(|at| *at < address) as u32);
        Some(())
    }
}

/// What `code` says of the function `place` names: nothing where every
/// exception just leaves it, and `None` where code it names lies in no
/// function.
fn content(code: &HandledCode, place: &mut Places<'_>) -> Option<Option<Exceptions>> {
    if code.always.is_empty() && code.states.iter().all(State::is_empty) {
        return Some(None);
    }
    let decoded = (place.decode)(place.ordinal);
    place.own = decoded.instructions.iter().map(|row| row.address).collect();
    let state_at = |address: u64| {
        let at = code.regions.partition_point(|region| region.0 <= address);
        let (_, end, state) = *code.regions.get(at.checked_sub(1)?)?;
        (address < end && !code.states[state].is_empty()).then_some(state)
    };
    // In runs: a state's hash is made once, where it first counts, so that
    // the functions it names are numbered in the order of the code.
    let mut hashes: HashMap<usize, u64> = HashMap::new();
    let mut handlers = BTreeSet::new();
    let mut hash_of = |state: Option<usize>, place: &mut Places<'_>| -> Option<u64> {
        let Some(state) = state else { return Some(0) };
        if let Some(hash) = hashes.get(&state) {
            return Some(*hash);
        }
        let hash = steps_hash(&code.states[state], place)?;
        handlers.extend(handlers_hash(&code.states[state]));
        hashes.insert(state, hash);
        Some(hash)
    };
    let mut calls = Runs::new(b'c');
    let mut instructions = Runs::new(b'i');
    for row in &decoded.instructions {
        let own = state_at(row.address);
        if code.asynchronous {
            calls.push(hash_of(own, place)?);
        }
        if matches!(row.flow, Flow::Call) {
            let state = if code.by_return_address {
                state_at(row.address + u64::from(row.length))
            } else {
                own
            };
            calls.push(hash_of(state, place)?);
        } else if !code.by_return_address
            && let Some(state) = own.filter(|state| code.states[*state] != [TERMINATE])
        {
            instructions.push(hash_of(Some(state), place)?);
            continue;
        }
        instructions.push(0);
    }
    let (calls, any) = calls.finish();
    let (instructions, landing) = instructions.finish();
    let always = !code.always.is_empty()
        && (code.asynchronous
            || decoded
                .instructions
                .iter()
                .any(|row| matches!(row.flow, Flow::Call)));
    if !any && !landing && !always {
        return Some(None);
    }
    let mut hash = Hash::new(b'e');
    hash.byte(u8::from(code.asynchronous));
    hash.u64(calls);
    if always {
        hash.u64(steps_hash(&code.always, place)?);
        handlers.extend(handlers_hash(&code.always));
    }
    let mut kinds = Hash::new(b'k');
    for handler in &handlers {
        kinds.u64(*handler);
    }
    Some(Some(Exceptions {
        calls: hash.finish(),
        instructions,
        handlers: if handlers.is_empty() {
            0
        } else {
            kinds.finish()
        },
        ..Exceptions::default()
    }))
}

/// A hash of a sequence, and whether anything in it is not zero.
struct Runs {
    hash: Hash,
    last: (u64, u32),
    any: bool,
}

impl Runs {
    fn new(tag: u8) -> Self {
        Self {
            hash: Hash::new(tag),
            last: (0, 0),
            any: false,
        }
    }

    fn push(&mut self, value: u64) {
        self.any |= value != 0;
        if self.last.0 == value {
            self.last.1 += 1;
        } else {
            self.end_run();
            self.last = (value, 1);
        }
    }

    fn end_run(&mut self) {
        self.hash.u64(self.last.0);
        self.hash.u32(self.last.1);
    }

    fn finish(mut self) -> (u64, bool) {
        self.end_run();
        (self.hash.finish(), self.any)
    }
}

fn steps_hash(steps: &[Step], place: &mut Places<'_>) -> Option<u64> {
    let mut hash = Hash::new(b's');
    for step in steps {
        match step {
            Step::Handler(kind, qualifiers) => {
                hash.byte(b'H');
                hash.byte(*kind);
                hash.u32(*qualifiers);
            }
            Step::Type(name) => {
                hash.byte(b'T');
                hash.u32(name.len() as u32);
                hash.bytes(name.as_bytes());
            }
            Step::Number(value) => {
                hash.byte(b'N');
                hash.u64(*value);
            }
            Step::Code(address) => {
                hash.byte(b'C');
                place.hash(*address, &mut hash)?;
            }
        }
    }
    Some(hash.finish().max(1))
}

/// The handlers of a state and what they take, none where it has only
/// cleanups or ends the program.
fn handlers_hash(steps: &[Step]) -> Option<u64> {
    let mut hash = Hash::new(b'S');
    let mut any = false;
    for step in steps {
        match step {
            Step::Handler(kind, qualifiers) if *step != TERMINATE => {
                hash.byte(*kind);
                hash.u32(*qualifiers);
                any = true;
            }
            Step::Type(name) => {
                hash.byte(b'T');
                hash.u32(name.len() as u32);
                hash.bytes(name.as_bytes());
            }
            _ => {}
        }
    }
    any.then(|| hash.finish())
}

/// The tables of an ELF image, with the names of the types they take.
#[derive(Default)]
struct Elf {
    types: HashMap<(bool, u64), Option<String>>,
    /// The names of the variables the loader copies into the image, by
    /// address: type information of the runtime's, for one.
    copied: Option<HashMap<u64, String>>,
}

impl Elf {
    /// What the tables of the unwind rows over `start..end` say.
    fn handled_code(
        &mut self,
        image: &Image,
        (start, end): (u64, u64),
        unread: &[(u64, u64)],
    ) -> Result<Option<HandledCode>, String> {
        let at = unread.partition_point(|row| row.1 <= start);
        if unread.get(at).is_some_and(|row| row.0 < end) {
            return Err("its exception table is not read".to_owned());
        }
        let ranges = &image.unwind_facts().ranges;
        let tables = image.elf_x64_call_site_tables();
        let mut code = HandledCode::default();
        let first = ranges
            .range(..=start)
            .next_back()
            .map_or(start, |row| *row.0);
        for (row, row_end) in ranges.range(first..end.max(first)) {
            let Some(table) = tables.get(row).filter(|_| *row_end > start) else {
                continue;
            };
            let refused = || format!("the exception table of 0x{row:x} is not read");
            let terminate = code.states.len();
            code.states.push(vec![TERMINATE]);
            let mut chains: HashMap<u64, State> = HashMap::new();
            let mut at = *row;
            for site in &table.rows {
                if site.start > at {
                    code.regions.push((at, site.start, terminate));
                }
                at = site.end.max(at);
                let Some(pad) = site.landing_pad.filter(|_| site.end > site.start) else {
                    continue;
                };
                let mut state = vec![Step::Code(pad)];
                if site.action != 0 {
                    let chain = match chains.get(&site.action) {
                        Some(chain) => chain.clone(),
                        None => {
                            let chain = self.chain(image, table, site.action);
                            chain.ok_or_else(refused)?
                        }
                    };
                    state.extend(chain.iter().cloned());
                    chains.insert(site.action, chain);
                }
                code.regions.push((site.start, site.end, code.states.len()));
                code.states.push(state);
            }
            if at < *row_end {
                code.regions.push((at, *row_end, terminate));
            }
        }
        Ok((!code.states.is_empty()).then_some(code))
    }

    /// An action chain, in the order the personality routine tries it.
    fn chain(&mut self, image: &Image, table: &CallSiteTable, action: u64) -> Option<State> {
        let read = |address: u64, length: usize| {
            let mapped = image.read_mapped_prefix(address, length).ok()?;
            Some(mapped.bytes)
        };
        let mut steps = Vec::new();
        for clause in crate::lsda::clauses(table, action, &read)? {
            match clause {
                Clause::Cleanup => steps.push(Step::Number(0)),
                Clause::Catch { filter, entry } => {
                    self.caught(image, entry?, &mut steps)?;
                    // The selector the landing pad gets.
                    steps.push(Step::Number(filter as u64));
                }
                Clause::Specification { filter } => {
                    steps.push(Step::Handler(SPECIFICATION, 0));
                    for entry in crate::lsda::specification(table, filter, &read)? {
                        self.caught(image, entry, &mut steps)?;
                    }
                    steps.push(Step::Number(filter as u64));
                }
            }
        }
        Some(steps)
    }

    fn caught(&mut self, image: &Image, entry: Entry, steps: &mut State) -> Option<()> {
        let key = match entry {
            Entry::Any => {
                steps.push(Step::Handler(CATCH_ALL, 0));
                return Some(());
            }
            Entry::TypeInfo(address) => (false, address),
            Entry::Slot(slot) => (true, slot),
        };
        let copied = &mut self.copied;
        let name = self.types.entry(key).or_insert_with(|| {
            let (address, name) = image.elf_x64_type_info(entry);
            name.or_else(|| {
                let address = address.or((!key.0).then_some(key.1))?;
                let copied = copied.get_or_insert_with(|| {
                    let places = image.elf_copied_imports(MAX_RELATIVE_RELOCATIONS);
                    places.into_iter().map(|row| (row.0, row.2)).collect()
                });
                Some(copied.get(&address)?.strip_prefix("_ZTI")?.to_owned())
            })
        });
        let name = name.as_ref()?;
        steps.push(Step::Handler(CATCH, 0));
        // A leading `*` says how the library compares the name, which a
        // type_info has only where its name is not one for the program.
        steps.push(Step::Type(name.trim_start_matches('*').to_owned()));
        Some(())
    }
}

/// An MSVC type descriptor's decorated name. The name of an unnamed
/// namespace, which changes with the path of the source file, is left out.
pub(crate) fn type_name(image: &Image, descriptor: u64) -> Option<String> {
    const MAX_BYTES: u64 = 4096;
    let start = descriptor.checked_add(16)?;
    let name = mapped_bytes(image, start, start.checked_add(MAX_BYTES)?);
    let end = name.iter().position(|byte| *byte == 0)?;
    if end < 2 || name[0] != b'.' || !name[..end].iter().all(u8::is_ascii_graphic) {
        return None;
    }
    let mut rest = std::str::from_utf8(&name[..end]).ok()?;
    let mut kept = String::with_capacity(end);
    while let Some(at) = rest.find("?A0x") {
        let (before, after) = rest.split_at(at + 4);
        kept.push_str(before);
        rest = after.trim_start_matches(|digit: char| matches!(digit, '0'..='9' | 'a'..='f'));
    }
    kept.push_str(rest);
    Some(kept)
}

/// How the tables of a pair compare: the kind of change, and what is not
/// proven of them. Of functions whose instructions differ, only what the
/// handlers take is compared: where they are is no longer the same place.
pub(super) fn compare(old: &Features, new: &Features, pair: &Pair) -> (u16, u8) {
    let (one, other) = (old.exceptions_of(pair.old), new.exceptions_of(pair.new));
    if one.unread || other.unread {
        return (0, unproven::EXCEPTIONS);
    }
    let (of, nf) = (
        &old.functions[pair.old as usize],
        &new.functions[pair.new as usize],
    );
    if old.strict_of(of) != new.strict_of(nf) {
        let changed = one.handlers != other.handlers;
        return (u16::from(changed) * change::EXCEPTION_TABLE, 0);
    }
    if one.calls != other.calls {
        (change::EXCEPTION_TABLE, 0)
    } else if one.instructions != other.instructions {
        // A handler that only other instructions than calls go to is there
        // because the code was compiled for them to throw.
        let changed = one.handlers != other.handlers;
        (
            u16::from(changed) * change::EXCEPTION_TABLE,
            u8::from(!changed) * unproven::EXCEPTIONS,
        )
    } else {
        (0, 0)
    }
}
