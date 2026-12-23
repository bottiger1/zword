//! Whether two functions of the same instructions use the same functions,
//! texts and data at the same places.
//!
//! The kinds of change of a pair compare calls, texts and data each among
//! themselves: a text and a variable that changed places in a call are the
//! same texts and the same data. Here each reference is compared with the
//! one of the same instruction.

use std::collections::{BTreeMap, BTreeSet};

use iced_x86::{Instruction, OpKind, Register};

use super::{
    contents::{self, Contents},
    exceptions,
    facts::{Build, is_virtual_table},
    features::Reference,
    matcher::{Pair, Target, change},
    places::Taken,
};
use crate::function_index::Containing;

const CALLS: &str = "calls";
const DATA: &str = "data";
const TEXTS: &str = "texts";
const HANDLERS: &str = "exception handlers";
const THREAD: &str = "variables of the thread";
const PARTS: &str = "parts of the function";
const ADDRESSES: &str = "addresses in the code";

/// What two functions differ in, or may, beside their instructions.
#[derive(Debug, Default)]
pub(super) struct Rest {
    /// Kinds of change ([`change`]).
    pub differ: u16,
    pub unproven: BTreeSet<&'static str>,
}

/// Compare what the instructions of `codes`, those of the pair as
/// [`Reference::instruction`] counts them, refer to.
pub(super) fn rest<'a>(
    pair: &Pair,
    sides: [&Build<'a>; 2],
    codes: [&[Instruction]; 2],
    contents: &Contents<'_, 'a>,
) -> Rest {
    let mut out = Rest::default();
    if exceptions::compare(sides[0].features, sides[1].features, pair).1 != 0 {
        out.unproven.insert(HANDLERS);
    }
    let ordinals = [pair.old, pair.new];
    let references = |side: usize| {
        let features = sides[side].features;
        let function = &features.functions[ordinals[side] as usize];
        let mut out: BTreeMap<u32, Vec<&Reference>> = BTreeMap::new();
        for reference in features.references_of(function) {
            out.entry(reference.instruction)
                .or_default()
                .push(reference);
        }
        out
    };
    let (olds, news) = (references(0), references(1));
    let none = Vec::new();
    for (at, (old, new)) in codes[0].iter().zip(codes[1]).enumerate() {
        let at = at as u32;
        let (left, right) = (
            olds.get(&at).unwrap_or(&none),
            news.get(&at).unwrap_or(&none),
        );
        if left.len() != right.len() {
            out.unproven.insert(ADDRESSES);
            continue;
        }
        if left.is_empty() {
            if let Some(what) = unnamed(old, codes[0]).or(unnamed(new, codes[1])) {
                out.unproven.insert(what);
            } else if takes_memory(old)
                && old.memory_base() == Register::None
                && old.memory_displacement64() != new.memory_displacement64()
            {
                out.unproven.insert(ADDRESSES);
            }
            continue;
        }
        for (old, new) in left.iter().zip(right) {
            compare(pair, sides, contents, (old, new), &mut out);
        }
    }
    out
}

fn takes_memory(one: &Instruction) -> bool {
    (0..one.op_count()).any(|operand| one.op_kind(operand) == OpKind::Memory)
}

/// What an instruction without a reference goes to or uses that is none of
/// its numbers.
fn unnamed(one: &Instruction, code: &[Instruction]) -> Option<&'static str> {
    if matches!(
        one.op0_kind(),
        OpKind::NearBranch16 | OpKind::NearBranch32 | OpKind::NearBranch64
    ) {
        let outside = super::shifts::place_of(code, one.near_branch_target()).is_none();
        return outside.then_some(CALLS);
    }
    if one.is_ip_rel_memory_operand() {
        return Some(ADDRESSES);
    }
    // `fs:-8` is a variable of the program; `fs:0x28` is the system's.
    let thread = matches!(one.segment_prefix(), Register::FS | Register::GS);
    (takes_memory(one) && thread && (one.memory_displacement64() as i64) < 0).then_some(THREAD)
}

fn compare<'a>(
    pair: &Pair,
    sides: [&Build<'a>; 2],
    contents: &Contents<'_, 'a>,
    (old, new): (&Reference, &Reference),
    out: &mut Rest,
) {
    let transfer = old.kind.is_transfer();
    if old.kind != new.kind
        || old.width != new.width
        || old.through != new.through
        || old.indexed != new.indexed
    {
        out.unproven.insert(if transfer { CALLS } else { DATA });
        return;
    }
    let (differs, unknown) = if transfer {
        (change::CALL_TARGETS, CALLS)
    } else {
        (change::DATA, DATA)
    };
    let target = |side: usize, reference: &Reference| {
        let resolver = &sides[side].resolver;
        let target = resolver.target(reference.kind, reference.target, reference.width);
        // A text that only code reads.
        let place = sides[side]
            .features
            .place_at(reference.target, reference.access());
        match place {
            Some(place) if matches!(target, Target::Other) && place.text && !place.writable => {
                Target::String(place.content)
            }
            _ => target,
        }
    };
    match (target(0, old), target(1, new)) {
        (Target::Function(left), Target::Function(right))
        | (Target::Indirect(_, left), Target::Indirect(_, right)) => {
            if (left, right) == (pair.old, pair.new) {
                return;
            }
            match contents.one_function(left, right) {
                // A part of the function's own code is a part of the change.
                Some(true) => {
                    let part = contents.pair_of(left).filter(|pair| pair.part);
                    if part.is_some_and(|part| !part.identical) {
                        out.unproven.insert(PARTS);
                    }
                }
                Some(false) => out.differ |= differs,
                None => _ = out.unproven.insert(unknown),
            }
        }
        (Target::Import(left), Target::Import(right)) => {
            if left != right {
                out.differ |= differs;
            }
        }
        (Target::String(_), Target::String(_)) => {
            let text = |side: usize, reference: &Reference| sides[side].data.text(reference.target);
            match (text(0, old), text(1, new)) {
                (Some(left), Some(right)) => {
                    if left != right {
                        out.differ |= change::STRINGS;
                    } else if sides[0].ends(old.target) != sides[1].ends(new.target) {
                        out.unproven.insert(TEXTS);
                    }
                }
                _ => _ = out.unproven.insert(TEXTS),
            }
        }
        (Target::Other, Target::Other) if transfer => {
            // Into the middle of itself, at a place the listing has.
            let inside = |side: usize, reference: &Reference| {
                matches!(
                    sides[side].index.containing(reference.target),
                    Containing::Inside(_)
                )
            };
            if inside(0, old) && inside(1, new) {
                out.unproven.insert(PARTS);
            } else {
                out.unproven.insert(CALLS);
            }
        }
        (Target::Other, Target::Other) => data(pair, sides, contents, (old, new), out),
        (Target::String(_), _) | (_, Target::String(_)) => {
            out.differ |= change::STRINGS | differs;
        }
        _ => out.differ |= differs,
    }
}

fn data<'a>(
    pair: &Pair,
    sides: [&Build<'a>; 2],
    contents: &Contents<'_, 'a>,
    (old, new): (&Reference, &Reference),
    out: &mut Rest,
) {
    let place = |side: usize, reference: &Reference| {
        let features = sides[side].features;
        features.place_at(reference.target, reference.access())
    };
    let places = (place(0, old), place(1, new));
    if let (Some(left), Some(right)) = places
        && (left.jump_table || right.jump_table)
    {
        if !(left.jump_table && right.jump_table && left.content == right.content) {
            out.unproven.insert(ADDRESSES);
        }
        return;
    }
    let (left, right) = (sides[0].inside(old.target), sides[1].inside(new.target));
    match (left.is_empty(), right.is_empty()) {
        (true, true) => {
            // A number that is read from read-only data.
            let bytes = |side: usize, reference: &Reference| {
                let build = sides[side];
                let width = u64::from(reference.width);
                (width != 0
                    && !reference.indexed
                    && !build.data.writable(reference.target)
                    && !build.holds_pointer(reference.target, width))
                .then(|| {
                    let bytes = (build.image)
                        .read_mapped_bytes(reference.target, width as usize)
                        .ok()?;
                    Some(bytes.bytes.to_vec())
                })
                .flatten()
            };
            match (bytes(0, old), bytes(1, new)) {
                (Some(left), Some(right)) if left == right => {}
                (Some(_), Some(_)) => out.differ |= change::CONSTANTS,
                _ => _ = out.unproven.insert(DATA),
            }
            return;
        }
        (false, false) => {}
        _ => {
            out.unproven.insert(DATA);
            return;
        }
    }
    if left.is_disjoint(&right) {
        let near = |side: usize, at: u64| sides[side].holders(at, Taken::Unknown);
        if near(0, old.target).is_disjoint(&near(1, new.target)) {
            out.differ |= change::DATA;
        } else {
            out.unproven.insert(DATA);
        }
        return;
    }
    let one_place = |side: usize, reference: &Reference| {
        let data = &sides[side].data;
        let name = data.name_of(reference.target);
        name.is_some_and(|(name, _)| data.one_place(name))
    };
    let used = |side: usize, function: u32, reference: &Reference| {
        sides[side].taken(function, reference) == Taken::Used
    };
    // The end of what lies before it in one build must be that in the other.
    let same = left == right
        && one_place(0, old)
        && one_place(1, new)
        && (sides[0].ends(old.target) == sides[1].ends(new.target)
            || used(0, pair.old, old) && used(1, pair.new, new));
    if !same {
        out.unproven.insert(DATA);
        return;
    }
    let (Some(old), Some(new)) = (sides[0].start_of(old.target), sides[1].start_of(new.target))
    else {
        return;
    };
    // What the program may write says nothing of the function; the kinds of
    // change of the pair say where the files differ.
    if contents.writable((old, new)) {
        return;
    }
    let found = contents.read((old, new));
    let is_table = left.iter().any(|(name, _)| is_virtual_table(name));
    if is_table && (found.changed || !found.unknown.is_empty()) {
        out.unproven.insert(contents::VIRTUAL);
    } else if found.changed || !found.reached.is_empty() {
        out.differ |= change::DATA;
    } else if !found.unknown.is_empty() {
        out.unproven.insert(DATA);
    }
}
