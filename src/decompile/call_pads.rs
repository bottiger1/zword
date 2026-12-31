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
//! [`Rows::of`] reads from the function's graph where the exceptions of each
//! call go. [`calls`] finds which lines print the calls, by the instructions
//! their tokens cite, and gives what each callee is called there. A callee all
//! of whose calls go one way may be joined; [`Calls::mark`] makes every other
//! call a line of its own kind while the rules run.

use std::collections::{BTreeMap, BTreeSet};

use crate::analysis::FunctionGraph;

use super::SourceLine;
use super::guesses::{code_ranges, ident_byte, in_code};
use super::provenance::Provenance;
use super::tokens::TokenKind;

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
const KEYWORDS: [&str; 9] = [
    "if", "while", "for", "switch", "return", "sizeof", "do", "else", "case",
];
/// How a callee that is no name is called here.
const COMPUTED: &str = "*";

/// The calls of a text by what they are called there: whether the exceptions
/// of all calls of that name go the same way.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) enum Calls {
    /// Not known.
    #[default]
    Unread,
    /// No two calls of one function go different ways.
    Alike,
    Named(BTreeMap<String, bool>),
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

/// [`calls`] of the stored text `artifact` of the function at `entry`, which
/// is read for its provenance only where two calls differ.
pub(crate) fn stored_calls(
    root: &std::path::Path,
    binary_id: &str,
    entry: u64,
    artifact: &str,
    rows: Option<&Rows>,
    stored: &[SourceLine],
    shown: &dyn Fn(usize) -> Option<String>,
) -> Calls {
    let Some(rows) = rows else {
        return Calls::Unread;
    };
    if !rows.apart {
        return Calls::Alike;
    }
    let provenance = crate::decomp_store::read_provenance_for_evidence(
        root,
        binary_id,
        entry,
        artifact,
        MAX_PROVENANCE_BYTES,
    );
    let calls = match provenance {
        Ok(Some(provenance)) => calls(rows, stored, shown, &provenance),
        _ => Calls::Unread,
    };
    // Some differ, and which do is not known: any may.
    if calls == Calls::Unread {
        return Calls::Named(BTreeMap::new());
    }
    calls
}

/// What the calls of a function are called in `shown`, line for line the text
/// of the `stored` lines, and which of those names stand for calls whose
/// exceptions go different ways by `rows`. The text of the function ends at
/// its brace; what follows is that of its landing pads.
pub(crate) fn calls(
    rows: &Rows,
    stored: &[SourceLine],
    shown: &dyn Fn(usize) -> Option<String>,
    provenance: &Provenance,
) -> Calls {
    let ways: BTreeMap<u64, Way> = (provenance.calls.iter())
        .map(|call| (call.address, rows.way(call.address, call.tail)))
        .collect();
    let mut names: BTreeMap<String, BTreeSet<&Way>> = BTreeMap::new();
    let mut printed = BTreeSet::new();
    for (at, line) in stored.iter().enumerate() {
        if line.text == "}" {
            break;
        }
        let mut here = BTreeSet::new();
        for token in &line.tokens {
            let text = (line.text.as_bytes()).get(token.start as usize);
            let callee = matches!(token.kind, TokenKind::Function | TokenKind::Import);
            if callee || token.kind == TokenKind::Punct && text == Some(&b'(') {
                here.extend(
                    (provenance.members(token.origin).iter())
                        .filter_map(|&insn| Some(provenance.instructions.get(insn as usize)?.0))
                        .filter(|address| ways.contains_key(address)),
                );
            }
        }
        let Some(text) = shown(at) else {
            printed.extend(here);
            continue;
        };
        let callees = callees(&text);
        if callees.is_empty() && !here.is_empty() {
            return Calls::Unread;
        }
        for (name, _) in callees {
            (names.entry(name).or_default()).extend(here.iter().map(|address| &ways[address]));
        }
        printed.extend(here);
    }
    // One the lines do not cite could be any of them.
    let missing = (provenance.calls.iter())
        .any(|call| !call.keeps_result && !printed.contains(&call.address));
    if missing {
        return Calls::Unread;
    }
    Calls::Named(
        (names.into_iter())
            .map(|(name, ways)| (name, ways.len() < 2))
            .collect(),
    )
}

/// The callees of the calls in the code of `line`, each with the place behind
/// its `(`, or none for a call without one.
fn callees(line: &str) -> Vec<(String, Option<usize>)> {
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
        {
            found.push((line[from..at].to_owned(), None));
        }
        match byte {
            b')' => group = open.pop().map(|from: usize| &line[from + 1..at]),
            b'(' => {
                let before = line[..at].bytes().next_back().unwrap_or(b' ');
                let name = &line[..at];
                let name = &name[name
                    .rfind(|c: char| !(c == '_' || c.is_ascii_alphanumeric()))
                    .map_or(0, |at| at + 1)..];
                let callee = match before {
                    b')' if group.is_some_and(is_cast) => None,
                    b')' | b']' | b'>' => Some(COMPUTED),
                    _ if name.is_empty() || KEYWORDS.contains(&name) => None,
                    _ => Some(name),
                };
                if let Some(callee) = callee {
                    found.push((callee.to_owned(), Some(at + 1)));
                }
                open.push(at);
            }
            _ => {}
        }
    }
    found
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
            Self::Unread if !pads => return true,
            Self::Unread => None,
            Self::Named(names) => Some(names),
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
