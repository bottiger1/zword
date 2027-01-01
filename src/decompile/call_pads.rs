//! Which calls of a function an exception leaves alike, for the rules of the
//! `--readable` view that print two copies of the same lines once
//! (`super::equal_ends`).
//!
//! ```c
//! if (a == 0) { Guard g(1); may(b); } else if (b != 7) { Guard g(2); may(b); }
//! ```
//!
//! has two calls `may(b)` that differ in nothing but the landing pad of their
//! rows in the call-site table: a compiler keeps them apart for that alone.
//! Printed as `if (a == 0 || b != 7) may(b);` the text would not say any more
//! which cleanup runs.
//!
//! Nor is one name one function: `may(int)` and `may(unsigned)` both print as
//! `may(rsi)`.
//!
//! [`Rows::of`] reads from the function's graph where the exceptions of each
//! call go. [`calls`] finds which lines print the calls, by the instructions
//! their tokens cite, and gives what each callee is called there. A name all of
//! whose calls call one function and go one way may be joined; [`Calls::mark`] makes every other
//! call a line of its own kind while the rules run.

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::FunctionGraph;

use super::SourceLine;
use super::calls::CalleeKind;
use super::guesses::{code_ranges, ident_byte, in_code};
use super::provenance::Provenance;
use super::stack_floor::GraphFacts;
use super::tokens::{EntityRef, Token, TokenKind};

/// The way of a call that no row covers.
const UNCOVERED: usize = 0;
/// The way of a call whose row has no landing pad, and of a tail call: the
/// exception goes on to the caller.
const PASSED_ON: usize = 1;
/// The ways one call's exceptions go: those of all rows that cover it.
type Way = BTreeSet<usize>;
const MAX_PROVENANCE_BYTES: u64 = 16 << 20;
/// What a marked call has as its first argument.
const MARK: &str = "_apart";
/// Calls that are spelled without a list of arguments.
const WORDS: [&str; 3] = ["delete", "new", "throw"];
/// What stands before a `(` and is no callee.
const KEYWORDS: [&str; 10] = [
    "if", "while", "for", "switch", "return", "sizeof", "typeid", "do", "else", "case",
];
/// How a callee that is no name is called here.
const COMPUTED: &str = "*";

/// The calls of a text by what they are called there: whether the exceptions
/// of all calls of that name go the same way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Calls {
    /// Not known: any two may differ. (Tests of the view's rules write texts
    /// without code behind them.)
    #[cfg_attr(not(test), default)]
    Unread,
    /// All of them are.
    #[cfg_attr(test, default)]
    Alike,
    Named(BTreeMap<String, bool>),
    /// As [`Self::Named`], or for none [`Self::Alike`], by what is called
    /// alone. Where the exceptions go is not known.
    ByTarget(Option<BTreeMap<String, bool>>),
}

/// What a call calls.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Target {
    At(u64),
    /// What the import slot at this address holds.
    Slot(u64),
    /// What the text computes: two that print alike call one function.
    Computed,
    /// Not known for the call at this address.
    Unknown(u64),
}

/// Where the exceptions of a function's calls go.
pub(crate) struct Rows {
    /// Address ranges, each with a way.
    ranges: Vec<(std::ops::Range<u64>, usize)>,
    /// Whether two calls of one function go different ways.
    pub apart: bool,
}

impl Rows {
    /// The rows of `graph`'s exception tables; `None` where they are not
    /// known.
    pub fn of(graph: &FunctionGraph) -> Option<Self> {
        if graph.architecture != "x86_64" {
            return None;
        }
        let mut rows = Self {
            ranges: Vec::new(),
            apart: false,
        };
        let Some(cleanup) = graph.exception_cleanup.as_deref() else {
            return Some(rows);
        };
        let evidence = &cleanup.evidence;
        if evidence.go_recovery.is_some()
            || evidence.macho_lsda_type_table.is_some()
            || evidence.call_sites.len() >= crate::analysis::MAX_PAD_ROWS
        {
            return None;
        }
        let mut ways = Vec::new();
        for row in &evidence.call_sites {
            let way = match row.landing_pad {
                None => PASSED_ON,
                Some(pad) => {
                    let way = (pad, row.action, &row.clauses);
                    let at = ways.iter().position(|known| *known == way);
                    PASSED_ON
                        + 1
                        + at.unwrap_or_else(|| {
                            ways.push(way);
                            ways.len() - 1
                        })
                }
            };
            (rows.ranges).push((row.protected_start..row.protected_end, way));
        }
        let regions = super::try_regions::of(graph);
        for region in regions {
            let way = PASSED_ON + ways.len() + region.number;
            (rows.ranges).extend(region.ranges.into_iter().map(|range| (range, way)));
        }
        // By the function called, and all that call one they compute.
        let mut callees: BTreeMap<Option<u64>, BTreeSet<Way>> = BTreeMap::new();
        let blocks: BTreeSet<u64> = graph.blocks.iter().map(|block| block.start).collect();
        for record in graph.blocks.iter().flat_map(|block| &block.instructions) {
            let tail = !record.flow.contains("call");
            let target = near_target(record.address, &record.bytes);
            if tail && !target.is_some_and(|target| !blocks.contains(&target)) {
                continue;
            }
            (callees.entry(target).or_default()).insert(rows.way(record.address, tail));
        }
        rows.apart = callees.values().any(|ways| ways.len() > 1);
        Some(rows)
    }

    /// The rows that cover the call at `address`.
    fn way(&self, address: u64, tail: bool) -> Way {
        if self.ranges.is_empty() {
            // No tables: every exception goes on to the caller.
            return Way::from([PASSED_ON]);
        }
        if tail {
            return Way::from([PASSED_ON]);
        }
        let mut way: Way = (self.ranges.iter())
            .filter(|(range, _)| range.contains(&address))
            .map(|(_, way)| *way)
            .collect();
        if way.is_empty() {
            way.insert(UNCOVERED);
        }
        way
    }
}

/// The target of a near call or jump with a 32-bit displacement, and of a
/// short jump.
fn near_target(address: u64, bytes: &str) -> Option<u64> {
    let bytes = crate::ir::decode_hex(bytes)?;
    // (`bnd jmp`, `notrack` and the operand-size prefix before a call.)
    let at = bytes
        .iter()
        .position(|byte| !matches!(byte, 0xf2 | 0x3e | 0x66 | 0x48))?;
    let end = address + bytes.len() as u64;
    let step = match bytes[at..] {
        [0xe8 | 0xe9, a, b, c, d] => i64::from(i32::from_le_bytes([a, b, c, d])),
        [0xeb, a] => i64::from(a as i8),
        _ => return None,
    };
    Some(end.wrapping_add_signed(step))
}

/// The target of a call or jump through a slot at an address of its own
/// (`call [rip+0x2000]`), else [`near_target`].
fn stated_target(address: u64, bytes: &str) -> Option<Target> {
    if let Some(target) = near_target(address, bytes) {
        return Some(Target::At(target));
    }
    let bytes = crate::ir::decode_hex(bytes)?;
    let at = (bytes.iter()).position(|byte| !matches!(byte, 0xf2 | 0x3e | 0x48))?;
    let [0xff, 0x15 | 0x25, a, b, c, d] = bytes[at..] else {
        return None;
    };
    let step = i64::from(i32::from_le_bytes([a, b, c, d]));
    let end = address + bytes.len() as u64;
    Some(Target::Slot(end.wrapping_add_signed(step)))
}

/// Which of the calls of the stored text `artifact` of the function at `entry`
/// are alike, by what they call and by the rows of `facts`. `shown` gives the
/// lines as the view prints them. Two functions may
/// print one name: `may(int)` and `may(unsigned)`. The provenance of the text
/// is read only where the lines alone do not say that all is alike.
pub(crate) fn stored_calls(
    root: &std::path::Path,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    facts: &GraphFacts,
    stored: &[SourceLine],
    shown: &dyn Fn(usize) -> Option<String>,
) -> Calls {
    let rows = facts.rows.as_ref();
    if !rows.is_some_and(|rows| rows.apart) && facts.x86_64 && one_target_each(stored, shown) {
        return if rows.is_some() {
            Calls::Alike
        } else {
            Calls::ByTarget(None)
        };
    }
    let provenance = crate::decomp_store::read_provenance_for_evidence(
        root,
        binary_id,
        entry,
        artifact,
        MAX_PROVENANCE_BYTES,
    );
    match provenance {
        Ok(Some(provenance)) => calls(rows, stored, shown, &provenance),
        _ => Calls::Unread,
    }
}

/// Whether the call instructions that the lines of the function in `stored`
/// cite show that each name `shown` prints for two calls or more is one
/// function.
fn one_target_each(stored: &[SourceLine], shown: &dyn Fn(usize) -> Option<String>) -> bool {
    let mut targets: BTreeMap<String, Option<Target>> = BTreeMap::new();
    for (at, line) in stored.iter().enumerate() {
        if line.text == "}" {
            break;
        }
        let Some(text) = shown(at) else {
            continue;
        };
        let names = callees(&text);
        if names.is_empty() && !line.call_sites.is_empty() {
            return false;
        }
        let target = match (&names[..], &line.call_sites[..]) {
            ([(name, _)], [site]) => stated_target(site.source.address, &site.source.bytes)
                .or_else(|| (site.indirect && name == COMPUTED).then_some(Target::Computed)),
            _ => None,
        };
        for (name, _) in names {
            match targets.entry(name) {
                Entry::Vacant(entry) => {
                    entry.insert(target);
                }
                Entry::Occupied(known) => {
                    if target.is_none() || *known.get() != target {
                        return false;
                    }
                }
            }
        }
    }
    true
}

/// What the calls of a function are called in `shown`, line for line the text
/// of the `stored` lines, and which of those names stand for calls of
/// different functions, or whose exceptions go different ways by `rows`. The
/// text of the function ends at its brace; what follows is that of its landing
/// pads.
fn calls(
    rows: Option<&Rows>,
    stored: &[SourceLine],
    shown: &dyn Fn(usize) -> Option<String>,
    provenance: &Provenance,
) -> Calls {
    let kinds: BTreeMap<u64, (Way, Target)> = (provenance.calls.iter())
        .map(|call| {
            let way = rows.map_or_else(Way::new, |rows| rows.way(call.address, call.tail));
            let target = match (call.target, call.import_slot) {
                (Some(target), _) => Target::At(target),
                (None, Some(slot)) => Target::Slot(slot),
                (None, None) if call.kind == CalleeKind::Indirect => Target::Computed,
                (None, None) => Target::Unknown(call.address),
            };
            (call.address, (way, target))
        })
        .collect();
    let mut names: BTreeMap<String, BTreeSet<&(Way, Target)>> = BTreeMap::new();
    let mut printed = BTreeSet::new();
    for (at, line) in stored.iter().enumerate() {
        if line.text == "}" {
            break;
        }
        let cited = |token: &Token| -> BTreeSet<u64> {
            (provenance.members(token.origin).iter())
                .filter_map(|&insn| Some(provenance.instructions.get(insn as usize)?.0))
                .filter(|address| kinds.contains_key(address))
                .collect()
        };
        let opens = |token: &Token| {
            token.kind == TokenKind::Punct
                && line.text.as_bytes().get(token.start as usize) == Some(&b'(')
        };
        let mut here: BTreeSet<u64> = (line.tokens.iter())
            .filter(|token| {
                matches!(token.kind, TokenKind::Function | TokenKind::Import) || opens(token)
            })
            .flat_map(cited)
            .collect();
        printed.extend(here.iter().copied());
        let Some(text) = shown(at) else {
            continue;
        };
        let callees = callees(&text);
        if callees.is_empty() && !here.is_empty() {
            return Calls::Unread;
        }
        // The call behind each name, where its bracket cites one.
        let places = self::callees(&line.text);
        let mut own: Vec<Option<u64>> = vec![None; callees.len()];
        if places.len() == callees.len() {
            for (own, (_, place)) in own.iter_mut().zip(places) {
                let bracket = place.and_then(|place| {
                    (line.tokens.iter())
                        .find(|token| opens(token) && token.start as usize + 1 == place)
                });
                let mut one = bracket.map(cited).unwrap_or_default();
                if one.len() == 1 {
                    *own = one.pop_first();
                }
            }
        }
        for address in own.iter().flatten() {
            here.remove(address);
        }
        // What is left could be any of the names without one, or not be read
        // as a call at all.
        let unread = own.iter().all(Option::is_some);
        for ((name, _), own) in callees.into_iter().zip(own) {
            let cited = own
                .iter()
                .chain(here.iter().filter(|_| unread || own.is_none()));
            (names.entry(name).or_default()).extend(cited.map(|address| &kinds[address]));
        }
    }
    // One the lines do not cite could be any of them.
    let missing = (provenance.calls.iter())
        .any(|call| !call.keeps_result && !printed.contains(&call.address));
    if missing {
        return Calls::Unread;
    }
    let names = (names.into_iter())
        .map(|(name, kinds)| (name, kinds.len() < 2))
        .collect();
    if rows.is_some() {
        Calls::Named(names)
    } else {
        Calls::ByTarget(Some(names))
    }
}

/// The names `shown` has for functions of the image and for imports, which no
/// store changes, by what the calls of the `stored` lines name. A call through
/// memory names neither there, whatever a view calls the object.
pub(crate) fn functions(
    stored: &[SourceLine],
    shown: &dyn Fn(usize) -> Option<String>,
) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut doubtful = BTreeSet::new();
    for (at, line) in stored.iter().enumerate() {
        let direct = |open: usize| {
            (line.tokens.iter()).any(|token| {
                matches!(token.kind, TokenKind::Function | TokenKind::Import)
                    && matches!(token.entity, Some(EntityRef::Address { .. }))
                    && token.start as usize + usize::from(token.len) + 1 == open
            })
        };
        let mut before: Vec<(String, bool)> = (callees(&line.text).into_iter())
            .filter_map(|(name, open)| open.map(|open| (name, direct(open))))
            .collect();
        if before.is_empty() {
            continue;
        }
        let Some(text) = shown(at) else {
            continue;
        };
        // By name, or through an object or an address.
        let mut after: Vec<(String, bool)> = (callees(&text).into_iter())
            .filter_map(|(name, open)| {
                let front = &text[..text[..open?].rfind(&name).unwrap_or(0)];
                let named = name != COMPUTED && !front.ends_with("->") && !front.ends_with('.');
                Some((name, named))
            })
            .collect();
        // What else the line calls by a name is there by the same one.
        before.retain(|(name, direct)| {
            let same = (!direct && name != COMPUTED)
                .then(|| after.iter().position(|(other, _)| other == name))
                .flatten();
            if let Some(place) = same {
                doubtful.insert(after.remove(place).0);
            }
            same.is_none()
        });
        // The conversions of the one text stand in the other in another way.
        before.retain(|(name, direct)| *direct || !intrinsic(name));
        after.retain(|(name, _)| !intrinsic(name) || before.iter().any(|(other, _)| other == name));
        let fits = before.len() == after.len()
            && (before.iter().zip(&after)).all(|((_, direct), (_, named))| direct == named);
        let names = after.into_iter().filter(|(_, named)| *named);
        if fits { &mut found } else { &mut doubtful }.extend(names.map(|(name, _)| name));
    }
    // A pointer may have the name of a function of another file.
    found.retain(|name| !doubtful.contains(name));
    found
}

/// Whether `name` is of those the compiler keeps for itself.
pub(super) fn intrinsic(name: &str) -> bool {
    name.starts_with("__") || name.starts_with("_mm_")
}

/// The callees of the calls in the code of `line`, each with the place behind
/// its `(`, or none for a call without one.
pub(super) fn callees(line: &str) -> Vec<(String, Option<usize>)> {
    let ranges = code_ranges(line);
    let bytes = line.as_bytes();
    let mut found = Vec::new();
    let mut open = Vec::new();
    let mut group = None;
    let mut start = None;
    for (at, &byte) in bytes.iter().enumerate() {
        if !in_code(&ranges, at) {
            start = None;
            continue;
        }
        if ident_byte(byte) {
            start = start.or(Some(at));
        } else if let Some(from) = start.take()
            && WORDS.contains(&&line[from..at])
            && !line[..from].ends_with("operator ")
        {
            found.push((line[from..at].to_owned(), None));
        }
        match byte {
            b')' => group = open.pop().map(|from: usize| &line[from + 1..at]),
            b'(' => {
                if let Some(callee) = spelled(&line[..at], group) {
                    found.push((callee.to_owned(), Some(at + 1)));
                }
                open.push(at);
            }
            _ => {}
        }
    }
    found
}

/// The callee whose `(` stands behind `before`, with its scopes and template
/// arguments; `group` is the last closed bracket. None where the `(` begins
/// no arguments.
fn spelled<'a>(mut before: &'a str, group: Option<&str>) -> Option<&'a str> {
    // A guessed name: `slot_1/*~*/(`.
    while let Some(text) = before.strip_suffix("*/") {
        before = &text[..text.rfind("/*")?];
    }
    // `a.operator==(b)`, `ns::handle<T>::operator T *(p)`, `operator delete[](p)`.
    if let Some(at) = before.rfind("operator")
        && !before[..at].bytes().next_back().is_some_and(ident_byte)
        && operator_name(&before[at + "operator".len()..])
    {
        return Some(&before[scope(&before[..at]).unwrap_or(at)..]);
    }
    if before.ends_with(')') {
        return (!group.is_some_and(is_cast)).then_some(COMPUTED);
    }
    if before.ends_with(']') {
        return Some(COMPUTED);
    }
    let Some(from) = scope(before) else {
        return Some(COMPUTED);
    };
    let name = &before[from..];
    (!name.is_empty() && !KEYWORDS.contains(&name)).then_some(name)
}

/// Where the name that ends `text` begins, with its scopes and template
/// arguments; none where the brackets of these do not close.
fn scope(text: &str) -> Option<usize> {
    let mut depth = 0;
    for (at, byte) in text.bytes().enumerate().rev() {
        match byte {
            b'>' if at == 0 || text.as_bytes()[at - 1] != b'-' => depth += 1,
            b'<' if depth > 0 => depth -= 1,
            _ if depth > 0 || byte == b':' || ident_byte(byte) => {}
            _ => return Some(at + 1),
        }
    }
    (depth == 0).then_some(0)
}

/// Whether `text` behind the word `operator` ends its name: a symbol, a
/// type, `new` or `delete`.
fn operator_name(text: &str) -> bool {
    let symbols = |text: &str| text.bytes().all(|byte| b"+-*/%^&|~!=<>[],".contains(&byte));
    match text.strip_prefix(' ') {
        Some(kind) => is_cast(kind.trim_end_matches("[]")),
        None => !text.is_empty() && symbols(text),
    }
}

/// Whether `(group)` in front of a `(` converts what follows: a type, as
/// the printer spells one, `uint64_t` or `struct node<int> *`.
fn is_cast(group: &str) -> bool {
    group.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
        && !group.contains("->")
        && (group.chars()).all(|c| c.is_ascii_alphanumeric() || "_:<>*&, ".contains(c))
}

impl Calls {
    /// Give each call in `lines` that may not be joined with another of its
    /// name an argument of its own, which [`unmark`] takes out. `pads`:
    /// landing pads stand behind the function. False: it cannot be said of a
    /// call.
    pub fn mark(&self, lines: &mut [String], pads: bool) -> bool {
        let alike = match self {
            Self::Alike => return true,
            Self::ByTarget(None) if !pads => return true,
            Self::ByTarget(_) if pads => None,
            Self::Unread | Self::ByTarget(None) => None,
            Self::Named(names) | Self::ByTarget(Some(names)) => Some(names),
        };
        let mut count = 0;
        for line in lines {
            for (name, place) in callees(line).into_iter().rev() {
                if alike.is_some_and(|names| names.get(&name) == Some(&true)) {
                    continue;
                }
                let Some(place) = place else {
                    return false;
                };
                let rest = if line[place..].starts_with(')') {
                    ""
                } else {
                    ", "
                };
                line.insert_str(place, &format!("{MARK}{count}{rest}"));
                count += 1;
            }
        }
        true
    }
}

/// Whether a line has what [`Calls::mark`] writes.
pub(crate) fn marked(line: &str) -> bool {
    line.contains(MARK)
}

pub(crate) fn unmark(line: &mut String) {
    while let Some(at) = line.find(MARK) {
        let digits = line[at + MARK.len()..]
            .bytes()
            .take_while(u8::is_ascii_digit)
            .count();
        let end = at + MARK.len() + digits;
        let end = end + if line[end..].starts_with(", ") { 2 } else { 0 };
        line.replace_range(at..end, "");
    }
}

#[cfg(test)]
#[path = "call_pads_tests.rs"]
mod tests;
