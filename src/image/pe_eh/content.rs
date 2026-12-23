//! The handler data of MSVC x64 owners read whole, as what happens to an
//! exception from each state of the code: `__C_specific_handler`'s scope
//! table, FuncInfo (`__CxxFrameHandler3`) and FuncInfo4
//! (`__CxxFrameHandler4`). Unlike the readers for the graphs, nothing is
//! left out: data that is not understood is an error.

use std::cell::Cell;

use crate::handled_code::{
    CATCH, CATCH_ALL, EXECUTE_HANDLER, FILTER, HandledCode, SPECIFICATION, State, Step,
};

use super::{dword, fh4::Cursor};

type Read<'a, 'bytes> = &'a dyn Fn(u64, u64) -> Option<(u64, &'bytes [u8])>;
type Parsed<T> = Result<T, &'static str>;

/// States of a function, rows of its other tables, and facts of all its
/// states together, at most.
const MAX_ROWS: u32 = 1 << 14;
const MAX_STEPS: usize = 1 << 20;

/// FuncInfo's flags: only exceptions a `throw` raises are handled (`/EHs`),
/// and none leaves the function (`noexcept`).
const SYNCHRONOUS: u32 = 1;
const NOEXCEPT: u32 = 4;
/// The same in a FuncInfo4 header.
const SYNCHRONOUS4: u8 = 0x20;
const NOEXCEPT4: u8 = 0x40;
/// The adjectives of a handler that catches everything (`HT_IsStdDotDot`).
const IS_DOT_DOT: u32 = 0x40;

/// An unwind map row: the state it leads to and what it runs on the way.
struct Unwind {
    to: Option<u32>,
    action: Option<State>,
}

struct Try {
    low: u32,
    high: u32,
    catch_high: u32,
    handlers: State,
}

/// The scope table at `table` of the function `start..end`: every scope
/// that covers an instruction, in the table's order.
pub(super) fn c_scopes(read: Read<'_, '_>, base: u64, table: u64) -> Parsed<HandledCode> {
    let count = word(read, table, 0)?;
    if count > MAX_ROWS {
        return Err("the C scope table exceeds its row limit");
    }
    let mut rows = Vec::new();
    let mut cuts = Vec::new();
    for index in 0..u64::from(count) {
        let row = table + 4 + index * 16;
        let [begin, end, handler, target] = words(read, row)?;
        if begin >= end {
            continue;
        }
        let mut steps = Vec::new();
        match (target, handler) {
            (0, 0) => return Err("a C scope has no handler"),
            (0, _) => {
                steps.push(Step::Number(0));
                steps.push(Step::Code(base + u64::from(handler)));
            }
            (_, 1) => steps.push(Step::Handler(EXECUTE_HANDLER, 0)),
            (_, _) => {
                steps.push(Step::Handler(FILTER, 0));
                steps.push(Step::Code(base + u64::from(handler)));
            }
        }
        if target != 0 {
            steps.push(Step::Code(base + u64::from(target)));
        }
        cuts.extend([begin, end]);
        rows.push((begin, end, steps));
    }
    cuts.sort_unstable();
    cuts.dedup();
    let mut found = HandledCode {
        by_return_address: true,
        asynchronous: true,
        ..HandledCode::default()
    };
    let mut steps = 0;
    for pair in cuts.windows(2) {
        let state: State = rows
            .iter()
            .filter(|(begin, end, _)| *begin <= pair[0] && pair[1] <= *end)
            .flat_map(|(_, _, steps)| steps.iter().cloned())
            .collect();
        steps += state.len();
        if steps > MAX_STEPS {
            return Err("the C scope table exceeds its size limit");
        }
        if !state.is_empty() {
            let region = (base + u64::from(pair[0]), base + u64::from(pair[1]));
            found.regions.push((region.0, region.1, found.states.len()));
            found.states.push(state);
        }
    }
    Ok(found)
}

/// The FuncInfo at `info` of code that ends at `end`.
pub(super) fn fh3(
    read: Read<'_, '_>,
    type_name: &dyn Fn(u64) -> Option<String>,
    base: u64,
    info: u64,
    end: u64,
) -> Parsed<HandledCode> {
    let [magic, states, unwind_map, tries] = words(read, info)?;
    let [try_map, ips, ip_map, _] = words(read, info + 16)?;
    // The three high bits are flags of basic block transformations.
    if !(0x1993_0520..=0x1993_0522).contains(&magic) {
        return Err("FuncInfo has an unknown magic number");
    }
    if states > MAX_ROWS || tries > MAX_ROWS || ips > MAX_ROWS {
        return Err("FuncInfo exceeds its row limits");
    }
    let caught = |adjectives: u32, descriptor: u32| caught(base, type_name, adjectives, descriptor);
    let mut always = Vec::new();
    if magic >= 0x1993_0521 {
        let list = u64::from(word(read, info, 32)?);
        if list != 0 {
            let count = word(read, list, 0)?;
            let types = u64::from(word(read, list, 4)?);
            if count > MAX_ROWS {
                return Err("an exception specification exceeds its row limit");
            }
            always.push(Step::Handler(SPECIFICATION, 0));
            for index in 0..u64::from(count) {
                always.extend(caught(
                    word(read, types, index * 20)?,
                    word(read, types, index * 20 + 4)?,
                )?);
            }
        }
    }
    let flags = if magic >= 0x1993_0522 {
        word(read, info, 36)?
    } else {
        0
    };
    if flags & !(SYNCHRONOUS | 2 | NOEXCEPT) != 0 {
        return Err("FuncInfo has unknown flags");
    }
    if flags & NOEXCEPT != 0 {
        always.push(crate::handled_code::TERMINATES);
    }
    let mut unwinds = Vec::new();
    for index in 0..u64::from(states) {
        let row = u64::from(unwind_map) + index * 8;
        let (to, action) = (word(read, row, 0)?, word(read, row, 4)?);
        unwinds.push(Unwind {
            to: (to != u32::MAX).then_some(to),
            action: (action != 0).then(|| vec![Step::Code(base + u64::from(action))]),
        });
    }
    let mut blocks = Vec::new();
    for index in 0..u64::from(tries) {
        let row = u64::from(try_map) + index * 20;
        let [low, high, catch_high, catches] = words(read, row)?;
        let array = u64::from(word(read, row, 16)?);
        if catches > MAX_ROWS {
            return Err("a try block exceeds its row limit");
        }
        let mut handlers = Vec::new();
        for index in 0..u64::from(catches) {
            let row = array + index * 20;
            let [adjectives, descriptor, object, handler] = words(read, row)?;
            handlers.extend(caught(adjectives, descriptor)?);
            handlers.push(Step::Number(object.into()));
            handlers.push(Step::Number(word(read, row, 16)?.into()));
            handlers.push(Step::Code(base + u64::from(handler)));
        }
        blocks.push(Try {
            low,
            high,
            catch_high,
            handlers,
        });
    }
    let mut changes = Vec::new();
    for index in 0..u64::from(ips) {
        let row = u64::from(ip_map) + index * 8;
        let state = word(read, row, 4)?;
        changes.push((
            base + u64::from(word(read, row, 0)?),
            (state != u32::MAX).then_some(state),
        ));
    }
    let mut found = handled(&unwinds, &blocks, &changes, end)?;
    found.always = always;
    found.asynchronous = flags & SYNCHRONOUS == 0;
    Ok(found)
}

/// The FuncInfo4 at `info` of the function `start..end`.
pub(super) fn fh4(
    read: Read<'_, '_>,
    type_name: &dyn Fn(u64) -> Option<String>,
    base: u64,
    info: u64,
    (start, end): (u64, u64),
) -> Parsed<HandledCode> {
    let budget = Cell::new(0);
    let cursor = |address| Cursor::new(read, &budget, base, address);
    let mut info = cursor(info);
    let header = info.byte()?;
    // 1: a catch funclet's, 2: a map per separate part, 4: basic block
    // transformations, 8 and 16: an unwind map and a try map follow.
    if header & 0x80 != 0 || header & 6 != 0 {
        return Err("FuncInfo4 has unsupported flags");
    }
    let unwind_map = if header & 8 != 0 {
        Some(info.rva()?)
    } else {
        None
    };
    let try_map = if header & 16 != 0 {
        Some(info.rva()?)
    } else {
        None
    };
    let ip_map = info.rva()?;
    let mut always = Vec::new();
    if header & NOEXCEPT4 != 0 {
        always.push(crate::handled_code::TERMINATES);
    }
    let mut unwinds: Vec<Unwind> = Vec::new();
    if let Some(map) = unwind_map {
        let mut cursor = cursor(map);
        let count = cursor.count()?;
        let mut origins = Vec::new();
        for _ in 0..count {
            let row = cursor.position;
            let packed = cursor.uint()?;
            // Back to the row of the next state, or to the map's start.
            let back = row
                .checked_sub(u64::from(packed >> 2))
                .ok_or("invalid FuncInfo4 unwind state")?;
            let to = if back == map {
                None
            } else {
                let to = origins.binary_search(&back);
                Some(to.map_err(|_| "invalid FuncInfo4 unwind state")? as u32)
            };
            origins.push(row);
            let action = match packed & 3 {
                0 => None,
                kind => {
                    let action = Step::Code(base + cursor.rva()?);
                    let mut steps = vec![Step::Number(kind.into()), action];
                    if kind != 3 {
                        // The frame offset of the object, or of what points
                        // to it.
                        steps.push(Step::Number(cursor.uint()?.into()));
                    }
                    Some(steps)
                }
            };
            unwinds.push(Unwind { to, action });
        }
    }
    let mut blocks = Vec::new();
    if let Some(map) = try_map {
        let mut rows = cursor(map);
        for _ in 0..rows.count()? {
            let (low, high) = (rows.uint()?, rows.uint()?);
            let catch_high = rows.uint()?;
            let mut catches = cursor(rows.rva()?);
            let mut handlers = Vec::new();
            for _ in 0..catches.count()? {
                let flags = catches.byte()?;
                let continuations = (flags >> 4) & 3;
                if flags & 0xc0 != 0 || continuations == 3 {
                    return Err("a FuncInfo4 handler has unsupported flags");
                }
                let adjectives = if flags & 1 != 0 { catches.uint()? } else { 0 };
                let descriptor = if flags & 2 != 0 { catches.rva()? } else { 0 };
                handlers.extend(caught(base, type_name, adjectives, descriptor as u32)?);
                if flags & 4 != 0 {
                    handlers.push(Step::Number(catches.uint()?.into()));
                }
                handlers.push(Step::Code(base + catches.rva()?));
                for _ in 0..continuations {
                    let at = if flags & 8 != 0 {
                        base + catches.rva()?
                    } else {
                        start + u64::from(catches.uint()?)
                    };
                    handlers.push(Step::Code(at));
                }
            }
            blocks.push(Try {
                low,
                high,
                catch_high,
                handlers,
            });
        }
    }
    let mut cursor = cursor(ip_map);
    let mut changes = Vec::new();
    let mut at = start;
    for _ in 0..cursor.count()? {
        at += u64::from(cursor.uint()?);
        changes.push((at, cursor.uint()?.checked_sub(1)));
    }
    let mut found = handled(&unwinds, &blocks, &changes, end)?;
    found.always = always;
    found.asynchronous = header & SYNCHRONOUS4 == 0;
    Ok(found)
}

/// What a handler catches.
fn caught(
    base: u64,
    type_name: &dyn Fn(u64) -> Option<String>,
    adjectives: u32,
    descriptor: u32,
) -> Parsed<State> {
    if descriptor == 0 {
        return Ok(vec![Step::Handler(CATCH_ALL, adjectives & !IS_DOT_DOT)]);
    }
    let name = type_name(base + u64::from(descriptor)).ok_or("a caught type has no name")?;
    Ok(vec![Step::Handler(CATCH, adjectives), Step::Type(name)])
}

/// The states of code whose state `changes` at the given addresses: for
/// each, the try blocks around it, inner ones first as the maps list them,
/// and what unwinding out of the function runs, with how much of that runs
/// before each block's handlers.
fn handled(
    unwinds: &[Unwind],
    blocks: &[Try],
    changes: &[(u64, Option<u32>)],
    end: u64,
) -> Parsed<HandledCode> {
    if !changes.is_sorted_by_key(|(at, _)| *at) {
        return Err("the map of states is not in the order of the code");
    }
    let mut found = HandledCode {
        by_return_address: true,
        ..HandledCode::default()
    };
    let mut known: std::collections::HashMap<u32, usize> = Default::default();
    let mut total = 0;
    for (index, (at, state)) in changes.iter().enumerate() {
        let next = changes.get(index + 1).map_or(end, |(next, _)| *next);
        let Some(state) = *state else { continue };
        if next <= *at {
            continue;
        }
        if state as usize >= unwinds.len() {
            return Err("a state has no unwind row");
        }
        let number = match known.get(&state) {
            Some(number) => *number,
            None => {
                let mut chain = Vec::new();
                let mut walk = Some(state);
                while let Some(state) = walk {
                    let row = unwinds.get(state as usize).ok_or("invalid unwind state")?;
                    if row.to.is_some_and(|to| to >= state) {
                        return Err("an unwind state leads to a later one");
                    }
                    chain.extend(row.action.iter().map(|action| (state, action)));
                    walk = row.to;
                }
                let mut steps = Vec::new();
                for block in blocks {
                    if (block.low..=block.high).contains(&state) {
                        let first = chain.iter().filter(|(at, _)| *at >= block.low);
                        steps.push(Step::Number(first.count() as u64));
                        steps.extend(block.handlers.iter().cloned());
                    } else if block.high < state && state <= block.catch_high {
                        // Inside one of the block's handlers.
                        steps.push(Step::Number(u64::MAX));
                    }
                }
                steps.push(Step::Number(chain.len() as u64));
                steps.extend(chain.into_iter().flat_map(|(_, action)| action.clone()));
                if steps == [Step::Number(0)] {
                    steps.clear();
                }
                total += steps.len();
                if total > MAX_STEPS {
                    return Err("the states exceed their size limit");
                }
                known.insert(state, found.states.len());
                found.states.push(steps);
                found.states.len() - 1
            }
        };
        found.regions.push((*at, next, number));
    }
    Ok(found)
}

fn word(read: Read<'_, '_>, at: u64, offset: u64) -> Parsed<u32> {
    let at = at.checked_add(offset).filter(|at| *at != 0);
    at.and_then(|at| read(at, 4))
        .map(|(_, bytes)| dword(bytes, 0) as u32)
        .ok_or("handler data is not immutable read-only data")
}

fn words(read: Read<'_, '_>, at: u64) -> Parsed<[u32; 4]> {
    let mut words = [0; 4];
    for (index, slot) in words.iter_mut().enumerate() {
        *slot = word(read, at, index as u64 * 4)?;
    }
    Ok(words)
}
