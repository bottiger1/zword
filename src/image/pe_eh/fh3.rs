//! Bounded x64 FH3 catch-continuation recovery. The parent has already
//! resolved the PE exception handler to the named __CxxFrameHandler3
//! import. The table layout is the one emitted by LLVM's
//! WinException::emitCXXFrameHandler3Table.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    ops::Range,
};

use iced_x86::{
    Code, Decoder, DecoderOptions, FlowControl, Instruction, InstructionInfoFactory, Mnemonic,
    OpAccess, Register,
};

use super::{ScopeEvidence, ScopeTarget, fh4::CatchContinuation, handler_flow::Target};

const FH3_MAGIC: u32 = 0x1993_0522;
const STD_CATCH_ALL: u32 = 0x40;
const CATCH_PREFIX: [u8; 13] = [
    0x48, 0x89, 0x54, 0x24, 0x10, // mov [rsp+16], rdx
    0x55, // push rbp
    0x48, 0x83, 0xec, 0x20, // sub rsp,32
    0x48, 0x8b, 0xea, // mov rbp,rdx
];
const CATCH_SUFFIX: [u8; 6] = [0x48, 0x83, 0xc4, 0x20, 0x5d, 0xc3];
const LEA_SIZE: usize = 7;
const CATCH_SIZE: usize = CATCH_PREFIX.len() + LEA_SIZE + CATCH_SUFFIX.len();
const CATCH_UNWIND_PREFIX: [u8; 8] = [
    0x19, 0x0a, 0x02, 0, // version 1, both handler flags, two codes
    0x0a, 0x32, // allocate 32 bytes at prologue offset 10
    0x06, 0x50, // push RBP at prologue offset 6
];

fn evidence<'a>(
    read: &impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
    base: u64,
    rva: u64,
    size: u64,
    why: &'static str,
) -> Result<(&'a [u8], ScopeEvidence), &'static str> {
    let (file_offset, bytes) = read(rva, size).ok_or(why)?;
    if bytes.len() as u64 != size {
        return Err(why);
    }
    Ok((
        bytes,
        ScopeEvidence {
            address: base.checked_add(rva).ok_or(why)?,
            file_offset,
            bytes: bytes.to_vec(),
        },
    ))
}

fn word(bytes: &[u8]) -> u32 {
    u32::from_le_bytes(bytes.try_into().expect("checked four-byte span"))
}

/// A catch funclet walked once: its exits, file offset and code.
type Walked<'a> = Result<(FuncletExits, u64, &'a [u8]), &'static str>;

fn words<const N: usize>(bytes: &[u8]) -> [u32; N] {
    std::array::from_fn(|index| word(&bytes[index * 4..(index + 1) * 4]))
}

/// Model one catch-all around an exact direct call, with no object or
/// cleanup, and a bounded funclet whose only return value is a code
/// address inside the parent. Other FH3 shapes stay explicitly partial.
/// `runtime_row` returns the mapped RVA, file offset and original bytes
/// of an exact record from the parent's validated exception directory.
pub(super) fn parse_scope<'a>(
    data_rva: u64,
    base: u64,
    owner: Range<u64>,
    read_xdata: impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
    read_code: impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
    runtime_row: impl Fn(u64) -> Option<(u64, u64, [u8; 12])>,
) -> Result<(Vec<ScopeTarget>, Vec<ScopeEvidence>), &'static str> {
    if data_rva % 4 != 0 {
        return Err("misaligned FH3 handler data");
    }
    let handler_rva = data_rva.checked_sub(4).ok_or("invalid FH3 handler field")?;
    let (handler_data, handler_data_evidence) = evidence(
        &read_xdata,
        base,
        handler_rva,
        8,
        "FH3 handler data is truncated",
    )?;
    let [handler, info_rva] = words(handler_data);
    let (info, info_evidence) = evidence(
        &read_xdata,
        base,
        info_rva.into(),
        40,
        "FH3 FuncInfo is truncated",
    )?;
    let [
        magic,
        states,
        unwind_rva,
        tries,
        try_rva,
        ips,
        ip_rva,
        unwind_help,
        types,
        flags,
    ] = words(info);
    if magic != FH3_MAGIC
        || (states, tries, ips, types) != (2, 1, 1, 0)
        || !matches!(flags, 1 | 5)
        || [info_rva, unwind_rva, try_rva, ip_rva]
            .iter()
            .any(|rva| *rva == 0 || rva % 4 != 0)
    {
        return Err("unsupported FH3 FuncInfo shape");
    }
    let (unwind, unwind_evidence) = evidence(
        &read_xdata,
        base,
        unwind_rva.into(),
        16,
        "FH3 unwind map is truncated",
    )?;
    if words::<4>(unwind) != [u32::MAX, 0, u32::MAX, 0] {
        return Err("unsupported FH3 cleanup action or unwind state");
    }
    let (t, try_evidence) = evidence(
        &read_xdata,
        base,
        try_rva.into(),
        20,
        "FH3 try map is truncated",
    )?;
    let [try_low, try_high, catch_high, catches, catches_rva] = words(t);
    if (try_low, try_high, catch_high, catches) != (0, 0, 1, 1)
        || catches_rva == 0
        || catches_rva % 4 != 0
    {
        return Err("unsupported FH3 try-state interval");
    }
    let (catch, handler_evidence) = evidence(
        &read_xdata,
        base,
        catches_rva.into(),
        20,
        "FH3 HandlerType is truncated",
    )?;
    let [attributes, type_rva, object, catch_rva, parent_frame] = words(catch);
    if (attributes, type_rva, object) != (STD_CATCH_ALL, 0, 0)
        || !(8..=0x78).contains(&parent_frame)
        || parent_frame % 8 != 0
        || unwind_help % 8 != 0
        || unwind_help
            .checked_add(8)
            .is_none_or(|end| end > parent_frame)
    {
        return Err("unsupported FH3 catch type or parent frame");
    }
    let (parent_prolog, parent_prolog_evidence) = evidence(
        &read_code,
        base,
        owner.start,
        4,
        "FH3 parent prologue is truncated",
    )?;
    if parent_prolog != [0x48, 0x83, 0xec, parent_frame as u8] {
        return Err("FH3 parent stack allocation does not match HandlerType");
    }

    let (ip, ip_evidence) = evidence(
        &read_xdata,
        base,
        ip_rva.into(),
        8,
        "FH3 IP-to-state map is truncated",
    )?;
    let [protected, state] = words(ip);
    let protected = u64::from(protected);
    let after_call = protected
        .checked_add(5)
        .ok_or("invalid FH3 protected call")?;
    let after_skip = protected
        .checked_add(7)
        .ok_or("invalid FH3 normal continuation")?;
    if state != try_low || protected < owner.start.saturating_add(4) || after_skip >= owner.end {
        return Err("FH3 protected call lies outside its owner");
    }
    let (call, call_evidence) = evidence(
        &read_code,
        base,
        protected,
        7,
        "FH3 protected call or skip is truncated",
    )?;
    if call[0] != 0xe8 || call[5] != 0xeb || call[6] as i8 <= 0 {
        return Err("unsupported FH3 protected call and normal skip");
    }
    after_call
        .checked_add_signed(i64::from(word(&call[1..5]) as i32))
        .filter(|&rva| read_code(rva, 1).is_some())
        .ok_or("FH3 protected direct call does not target mapped code")?;
    let join = after_skip
        .checked_add_signed(i64::from(call[6] as i8))
        .filter(|&join| join < owner.end && read_code(join, 1).is_some())
        .ok_or("FH3 normal skip does not rejoin the owner")?;
    let catch_rva = u64::from(catch_rva);
    let (runtime_rva, runtime_offset, runtime) =
        runtime_row(catch_rva).ok_or("FH3 catch has no exact runtime row")?;
    let [catch_start, catch_end, catch_unwind] = words(&runtime);
    let end = u64::from(catch_end);
    let body_size = end
        .checked_sub(catch_rva)
        .ok_or("invalid FH3 catch runtime interval")?;
    if u64::from(catch_start) != catch_rva
        || (catch_rva < owner.end && owner.start < end)
        || !matches!(usize::try_from(body_size).ok(), Some(n) if n == CATCH_SIZE || n == CATCH_SIZE + 1)
    {
        return Err("unsupported FH3 catch runtime interval");
    }
    let (catch_unwind_data, catch_unwind_evidence) = evidence(
        &read_xdata,
        base,
        catch_unwind.into(),
        16,
        "FH3 catch unwind info is truncated",
    )?;
    if catch_unwind_data[..8] != CATCH_UNWIND_PREFIX
        || words::<2>(&catch_unwind_data[8..]) != [handler, info_rva]
    {
        return Err("unsupported FH3 catch unwind info");
    }
    let (body, body_evidence) = evidence(
        &read_code,
        base,
        catch_rva,
        body_size,
        "FH3 catch code is truncated",
    )?;
    let lea_offset = CATCH_PREFIX.len();
    let suffix_offset = lea_offset + LEA_SIZE;
    if !body.starts_with(&CATCH_PREFIX)
        || body[lea_offset..lea_offset + 3] != [0x48, 0x8d, 0x05]
        || body[suffix_offset..CATCH_SIZE] != CATCH_SUFFIX
        || !matches!(&body[CATCH_SIZE..], [] | [0xcc])
    {
        return Err("unsupported FH3 catch continuation funclet");
    }
    let lea = &body[lea_offset..suffix_offset];
    let continuation = catch_rva
        .checked_add(suffix_offset as u64)
        .and_then(|next| next.checked_add_signed(i64::from(word(&lea[3..]) as i32)))
        .filter(|&rva| rva == after_skip && rva < join && read_code(rva, 1).is_some())
        .ok_or("FH3 catch continuation does not match the owner's exceptional entry")?;
    let va = |rva| base.checked_add(rva).ok_or("FH3 address overflow");
    let target = ScopeTarget {
        protected_start: va(protected)?,
        protected_end: va(after_call)?,
        target: va(continuation)?,
        file_offset: body_evidence
            .file_offset
            .checked_add(lea_offset as u64)
            .ok_or("FH3 catch evidence offset overflow")?,
        bytes: lea.to_vec(),
    };
    let runtime_evidence = ScopeEvidence {
        address: va(runtime_rva)?,
        file_offset: runtime_offset,
        bytes: runtime.to_vec(),
    };
    Ok((
        vec![target],
        vec![
            handler_data_evidence,
            info_evidence,
            unwind_evidence,
            try_evidence,
            handler_evidence,
            ip_evidence,
            parent_prolog_evidence,
            call_evidence,
            runtime_evidence,
            catch_unwind_evidence,
            body_evidence,
        ],
    ))
}

/// The callbacks an FH3 FuncInfo names, without the narrow shape above,
/// and the catch continuations [`Fh3Data::decode_continuations`] recovers
/// from the catch funclets' code.
#[derive(Debug)]
pub(crate) struct Fh3Data {
    pub function_info_address: u64,
    /// `dispUnwindHelp`: the 8 bytes the compiler reserves for the state
    /// the runtime keeps while it handles an exception, set to -2 at entry,
    /// from the stack pointer after the prologue. `None` where it is not a
    /// multiple of 8 above it.
    pub exception_state: Option<u32>,
    /// Non-null unwind map actions: cleanup funclets the runtime calls.
    pub unwind_actions: Vec<u64>,
    /// `HandlerType.dispOfHandler` of every catch: catch funclets. Each
    /// returns the address its parent continues at.
    pub catch_functions: Vec<u64>,
    /// Either the narrow shape of [`parse_scope`] matched, and the owner's
    /// scope targets are this FuncInfo's catch continuations, or every
    /// catch funclet's returns were decoded into `catch_continuations`.
    pub continuations_decoded: bool,
    /// The continuations inside the owner, one row per catch and target.
    pub catch_continuations: Vec<CatchContinuation>,
    /// Why some catch's continuations are not decoded.
    pub partial: Vec<&'static str>,
    /// The handler data, the FuncInfo, and the unwind map, try map and
    /// HandlerType arrays the callbacks were read from, in that order.
    pub witnesses: Vec<ScopeEvidence>,
    /// Every HandlerType row, in try-map order.
    handlers: Vec<Handler>,
    /// `nIPMapEntries` and `dispIPtoStateMap`.
    ip_map: (u32, u32),
    states: u32,
}

#[derive(Debug)]
struct Handler {
    /// The try block's `tryLow` and `tryHigh`.
    states: (u32, u32),
    adjectives: u32,
    /// `dispType`: 0 for `catch (...)`.
    type_rva: u32,
    catch_rva: u64,
}

const MAX_STATES: u32 = 1024;
const MAX_TRIES: u32 = 32;
const MAX_CATCHES: u32 = 32;
const MAX_CALLBACKS: usize = 120;
const WITNESS_CHUNK: u64 = 256;

/// The original bytes of a table as witnesses of at most 256 bytes each.
fn table_evidence<'a>(
    read: &impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
    base: u64,
    rva: u64,
    size: u64,
    why: &'static str,
    out: &mut Vec<ScopeEvidence>,
) -> Result<(), &'static str> {
    let mut at = 0;
    while at < size {
        let length = (size - at).min(WITNESS_CHUNK);
        out.push(evidence(read, base, rva + at, length, why)?.1);
        at += length;
    }
    Ok(())
}

/// Read the documented x64 FuncInfo (`magicNumber`, `maxState`,
/// `dispUnwindMap`, `nTryBlocks`, `dispTryBlockMap`, ...) behind the RVA at
/// `data_rva`, its `UnwindMapEntry` rows and, per `TryBlockMapEntry`, its
/// `HandlerType` rows. Every callback must be mapped original code.
pub(super) fn parse_general<'a>(
    data_rva: u64,
    base: u64,
    read_data: impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
    is_code: impl Fn(u64) -> bool,
) -> Result<Fh3Data, &'static str> {
    if data_rva % 4 != 0 {
        return Err("misaligned FH3 handler data");
    }
    let (pointer, pointer_evidence) = evidence(
        &read_data,
        base,
        data_rva,
        4,
        "FH3 handler data is truncated",
    )?;
    let info_rva = u64::from(word(pointer));
    if info_rva == 0 || info_rva % 4 != 0 {
        return Err("invalid FH3 FuncInfo address");
    }
    let (info, info_evidence) =
        evidence(&read_data, base, info_rva, 28, "FH3 FuncInfo is truncated")?;
    let [magic, states, unwind_rva, tries, try_rva, ips, ip_rva] = words(info);
    if !(0x1993_0520..=FH3_MAGIC).contains(&magic) {
        return Err("FH3 FuncInfo has an unknown magic number");
    }
    if states > MAX_STATES || tries > MAX_TRIES {
        return Err("FH3 FuncInfo exceeds its row limits");
    }
    let mut out = Fh3Data {
        function_info_address: base
            .checked_add(info_rva)
            .ok_or("FH3 FuncInfo address overflow")?,
        exception_state: evidence(&read_data, base, info_rva, 32, "FH3 FuncInfo is truncated")
            .ok()
            .map(|(info, _)| words::<8>(info)[7])
            .filter(|state| *state != 0 && state % 8 == 0 && *state <= i32::MAX as u32),
        unwind_actions: Vec::new(),
        catch_functions: Vec::new(),
        continuations_decoded: false,
        catch_continuations: Vec::new(),
        partial: Vec::new(),
        witnesses: vec![pointer_evidence, info_evidence],
        handlers: Vec::new(),
        ip_map: (ips, ip_rva),
        states,
    };
    let callback = |rva: u32| {
        let rva = u64::from(rva);
        is_code(rva)
            .then(|| base.checked_add(rva))
            .flatten()
            .ok_or("FH3 callback has no original code mapping")
    };
    if states != 0 {
        if unwind_rva == 0 || unwind_rva % 4 != 0 {
            return Err("invalid FH3 unwind map address");
        }
        table_evidence(
            &read_data,
            base,
            unwind_rva.into(),
            8 * u64::from(states),
            "FH3 unwind map is truncated",
            &mut out.witnesses,
        )?;
        for index in 0..u64::from(states) {
            let (row, _) = evidence(
                &read_data,
                base,
                u64::from(unwind_rva) + 8 * index,
                8,
                "FH3 unwind map is truncated",
            )?;
            let [to_state, action] = words(row);
            if to_state != u32::MAX && to_state >= states {
                return Err("invalid FH3 unwind state");
            }
            if action == 0 {
                continue;
            }
            if out.unwind_actions.len() == MAX_CALLBACKS {
                return Err("FH3 FuncInfo exceeds its callback limit");
            }
            out.unwind_actions.push(callback(action)?);
        }
    }
    if tries == 0 {
        return Ok(out);
    }
    if try_rva == 0 || try_rva % 4 != 0 {
        return Err("invalid FH3 try map address");
    }
    table_evidence(
        &read_data,
        base,
        try_rva.into(),
        20 * u64::from(tries),
        "FH3 try map is truncated",
        &mut out.witnesses,
    )?;
    for index in 0..u64::from(tries) {
        let (row, _) = evidence(
            &read_data,
            base,
            u64::from(try_rva) + 20 * index,
            20,
            "FH3 try map is truncated",
        )?;
        let [low, high, catch_high, catches, catches_rva] = words(row);
        if low > high
            || high > catch_high
            || catch_high >= states
            || catches == 0
            || catches > MAX_CATCHES
            || catches_rva == 0
            || catches_rva % 4 != 0
        {
            return Err("invalid FH3 try-state interval");
        }
        table_evidence(
            &read_data,
            base,
            catches_rva.into(),
            20 * u64::from(catches),
            "FH3 HandlerType is truncated",
            &mut out.witnesses,
        )?;
        for catch in 0..u64::from(catches) {
            let (handler, _) = evidence(
                &read_data,
                base,
                u64::from(catches_rva) + 20 * catch,
                20,
                "FH3 HandlerType is truncated",
            )?;
            if out.unwind_actions.len() + out.catch_functions.len() == MAX_CALLBACKS {
                return Err("FH3 FuncInfo exceeds its callback limit");
            }
            let [adjectives, type_rva, _, catch_rva, _] = words::<5>(handler);
            let function = callback(catch_rva)?;
            out.catch_functions.push(function);
            out.handlers.push(Handler {
                states: (low, high),
                adjectives,
                type_rva,
                catch_rva: catch_rva.into(),
            });
        }
    }
    Ok(out)
}

const MAX_IP_ENTRIES: u32 = 4096;
const MAX_CONTINUATIONS: usize = 128;
const MAX_PROTECTED_RANGES: usize = 128;
/// The longest catch funclet whose returns are decoded.
pub(super) const MAX_FUNCLET_BYTES: u64 = 4096;
const MAX_FUNCLET_STEPS: usize = 4096;

/// A catch funclet's code: the extent of its own exception directory row.
pub(super) struct FuncletCode<'a> {
    pub rva: u64,
    pub file_offset: u64,
    pub bytes: &'a [u8],
    /// The row and what else shows the extent is the funclet's.
    pub witnesses: Vec<ScopeEvidence>,
}

impl Fh3Data {
    /// Recover the continuation of every catch from its funclet's code
    /// (an FH3 catch funclet returns the address its parent continues at,
    /// which no table records), and each try block's guarded ranges inside
    /// `owner` (RVAs) from the IP-to-state map.
    ///
    /// `funclet` gives a catch funclet's code, `throws` the witnesses that
    /// prove a call a funclet ends in throws (None if unproved), and `in_family` whether an RVA
    /// lies in another function whose handler data names this FuncInfo
    /// (the parent, or a catch funclet whose nested catch continues in it).
    /// A continuation there belongs to that function. At most
    /// `witness_budget` witnesses are added.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn decode_continuations<'a>(
        &mut self,
        base: u64,
        owner: Range<u64>,
        read_data: impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
        funclet: impl Fn(u64) -> Option<FuncletCode<'a>>,
        throws: impl Fn(Target) -> Option<Vec<ScopeEvidence>>,
        in_family: impl Fn(u64) -> bool,
        witness_budget: usize,
    ) {
        let mut partial = BTreeSet::new();
        let mut witnesses = Vec::new();
        let intervals = match self.ip_intervals(base, &owner, &read_data, &mut witnesses) {
            Ok(intervals) => intervals,
            Err(error) => {
                self.partial.push(error);
                return;
            }
        };
        let mut continuations = Vec::new();
        let mut walked: BTreeMap<u64, Walked<'a>> = BTreeMap::new();
        for handler in &self.handlers {
            let exits =
                walked.entry(handler.catch_rva).or_insert_with(|| {
                    let code = funclet(handler.catch_rva)
                        .filter(|code| code.rva == handler.catch_rva)
                        .ok_or("FH3 catch funclet has no exact read-only unwind row")?;
                    let exits = funclet_exits(code.bytes, code.rva)?;
                    let mut proofs = Vec::new();
                    for &call in &exits.terminal_calls {
                        proofs.extend(throws(call).ok_or(
                            "FH3 catch funclet ends in a call that is not proved to throw",
                        )?);
                    }
                    witnesses.extend(code.witnesses);
                    witnesses.extend(proofs);
                    Ok((exits, code.file_offset, code.bytes))
                });
            let (exits, file_offset, code) = match exits {
                Ok((exits, file_offset, code)) => (&*exits, *file_offset, *code),
                Err(error) => {
                    partial.insert(*error);
                    continue;
                }
            };
            let (low, high) = handler.states;
            let mut ranges: Vec<Range<u64>> = Vec::new();
            for (state, range) in &intervals {
                if !(low..=high).contains(state) {
                    continue;
                }
                match ranges.last_mut() {
                    Some(last) if last.end == range.start => last.end = range.end,
                    _ => ranges.push(range.clone()),
                }
            }
            if ranges.len() > MAX_PROTECTED_RANGES {
                ranges.clear();
                partial.insert("FH3 protected ranges exceed their row limit");
            }
            for &(target, lea, length) in &exits.returns {
                if !owner.contains(&target) {
                    if !in_family(target) {
                        partial
                            .insert("FH3 catch continuation is outside the code of its FuncInfo");
                    }
                    continue;
                }
                if continuations.len() == MAX_CONTINUATIONS {
                    partial.insert("FH3 catch continuations exceed their row limit");
                    break;
                }
                let at = (lea - handler.catch_rva) as usize;
                let Some(bytes) = code.get(at..at + length) else {
                    partial.insert("FH3 catch funclet has no exact read-only unwind row");
                    continue;
                };
                let (Some(address), Some(target), Some(type_descriptor)) = (
                    base.checked_add(lea),
                    base.checked_add(target),
                    (handler.type_rva != 0)
                        .then(|| base.checked_add(handler.type_rva.into()))
                        .map_or(Some(None), |address| address.map(Some)),
                ) else {
                    partial.insert("FH3 address overflow");
                    continue;
                };
                continuations.push(CatchContinuation {
                    target,
                    catch_function: base + handler.catch_rva,
                    protected_ranges: ranges
                        .iter()
                        .map(|range| base + range.start..base + range.end)
                        .collect(),
                    evidence: ScopeEvidence {
                        address,
                        file_offset: file_offset + at as u64,
                        bytes: bytes.to_vec(),
                    },
                    type_descriptor,
                    qualifiers: handler.adjectives,
                });
            }
        }
        if witnesses.len() > witness_budget {
            partial.insert("FH3 catch evidence exceeds its witness row limit");
            continuations.clear();
            witnesses.clear();
        }
        self.witnesses.extend(witnesses);
        self.catch_continuations = continuations;
        self.continuations_decoded = partial.is_empty();
        self.partial.extend(partial);
    }

    /// The owner-local intervals of the IP-to-state map, with their state.
    /// Each entry's state holds from its IP to the next entry's.
    fn ip_intervals<'a>(
        &self,
        base: u64,
        owner: &Range<u64>,
        read_data: &impl Fn(u64, u64) -> Option<(u64, &'a [u8])>,
        witnesses: &mut Vec<ScopeEvidence>,
    ) -> Result<Vec<(u32, Range<u64>)>, &'static str> {
        let (count, rva) = self.ip_map;
        if count == 0 {
            return Ok(Vec::new());
        }
        if count > MAX_IP_ENTRIES {
            return Err("FH3 IP-to-state map exceeds its row limit");
        }
        if rva == 0 || !rva.is_multiple_of(4) {
            return Err("invalid FH3 IP-to-state map address");
        }
        let size = 8 * u64::from(count);
        let why = "FH3 IP-to-state map is truncated";
        let (_, map) = read_data(rva.into(), size).ok_or(why)?;
        if map.len() as u64 != size {
            return Err(why);
        }
        table_evidence(read_data, base, rva.into(), size, why, witnesses)?;
        let rows: Vec<[u32; 2]> = map
            .as_chunks::<8>()
            .0
            .iter()
            .map(|row| words::<2>(row))
            .collect();
        let mut out = Vec::new();
        for (index, &[ip, state]) in rows.iter().enumerate() {
            let next = rows.get(index + 1).map(|row| u64::from(row[0]));
            let start = u64::from(ip);
            if next.is_some_and(|next| next <= start) || (state != u32::MAX && state >= self.states)
            {
                return Err("invalid FH3 IP-to-state entry");
            }
            let end = next.unwrap_or(owner.end).min(owner.end);
            let start = start.max(owner.start);
            if state != u32::MAX && start < end {
                out.push((state, start..end));
            }
        }
        Ok(out)
    }
}

/// Where a catch funclet's paths end.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct FuncletExits {
    /// Per return: the address RAX holds, which a `lea rax, [rip+disp]`
    /// on every path to it loaded, and that instruction's RVA and length.
    pub returns: Vec<(u64, u64, usize)>,
    /// The calls after which a path runs off the funclet's end (through
    /// no-ops only): they must not return.
    pub terminal_calls: Vec<Target>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rax {
    Unknown,
    /// Loaded by the `lea` at this RVA, of this length.
    Address(u64, u64, u8),
}

/// Follow every path of the funclet whose code is `bytes` at `rva` and
/// track the value of RAX. A call clobbers RAX. A path ends at a return,
/// at `int3`, `int 29h` or `ud2`, or by running off the end right after a
/// call (and no-ops): the caller must prove that call throws. An indirect
/// jump, a branch out of the funclet, any other end, or a return of a
/// value other than one `lea rax, [rip+disp]` refuses the funclet.
pub(super) fn funclet_exits(bytes: &[u8], rva: u64) -> Result<FuncletExits, &'static str> {
    if bytes.is_empty() || bytes.len() as u64 > MAX_FUNCLET_BYTES {
        return Err("FH3 catch funclet is empty or too long to decode");
    }
    let end = rva + bytes.len() as u64;
    let mut factory = InstructionInfoFactory::new();
    let mut seen = BTreeSet::new();
    let mut work = VecDeque::from([(rva, Rax::Unknown, None::<Target>)]);
    let mut out = FuncletExits::default();
    while let Some(state) = work.pop_front() {
        if !seen.insert(state) {
            continue;
        }
        if seen.len() > MAX_FUNCLET_STEPS {
            return Err("FH3 catch funclet exceeds its decoding limit");
        }
        let (ip, rax, after_call) = state;
        if ip == end {
            match after_call {
                Some(call) => {
                    if !out.terminal_calls.contains(&call) {
                        out.terminal_calls.push(call);
                    }
                    continue;
                }
                None => return Err("FH3 catch funclet runs off its end"),
            }
        }
        if !(rva..end).contains(&ip) {
            return Err("FH3 catch funclet branches outside its code");
        }
        let mut decoder =
            Decoder::with_ip(64, &bytes[(ip - rva) as usize..], ip, DecoderOptions::NONE);
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            return Err("FH3 catch funclet has an undecodable instruction");
        }
        let next = instruction.next_ip();
        let rax = if instruction.code() == Code::Lea_r64_m
            && instruction.op0_register() == Register::RAX
            && instruction.is_ip_rel_memory_operand()
        {
            Rax::Address(
                instruction.ip_rel_memory_address(),
                ip,
                instruction.len() as u8,
            )
        } else if writes_rax(&mut factory, &instruction) {
            Rax::Unknown
        } else {
            rax
        };
        match instruction.flow_control() {
            FlowControl::Next => {
                let call = (instruction.mnemonic() == Mnemonic::Nop)
                    .then_some(after_call)
                    .flatten();
                work.push_back((next, rax, call));
            }
            FlowControl::UnconditionalBranch if instruction.is_jmp_short_or_near() => {
                work.push_back((instruction.near_branch_target(), rax, None));
            }
            FlowControl::ConditionalBranch if instruction.is_jcc_short_or_near() => {
                work.push_back((instruction.near_branch_target(), rax, None));
                work.push_back((next, rax, None));
            }
            FlowControl::Call | FlowControl::IndirectCall => {
                let call = match instruction.code() {
                    Code::Call_rel32_64 => Some(Target::Direct(instruction.near_branch_target())),
                    Code::Call_rm64
                        if instruction.is_ip_rel_memory_operand()
                            && instruction.segment_prefix() == Register::None =>
                    {
                        Some(Target::Slot(instruction.ip_rel_memory_address()))
                    }
                    _ => None,
                };
                work.push_back((next, Rax::Unknown, call));
            }
            FlowControl::Return => match rax {
                Rax::Address(target, lea, length) => {
                    let row = (target, lea, usize::from(length));
                    if !out.returns.contains(&row) {
                        out.returns.push(row);
                    }
                }
                Rax::Unknown => {
                    return Err(
                        "FH3 catch funclet returns a value that is not a code address it loads",
                    );
                }
            },
            FlowControl::Interrupt | FlowControl::Exception
                if matches!(instruction.code(), Code::Int3 | Code::Ud2)
                    || (instruction.code() == Code::Int_imm8
                        && instruction.immediate8() == 0x29) => {}
            _ => return Err("FH3 catch funclet has an unsupported transfer"),
        }
    }
    out.returns.sort_unstable();
    out.terminal_calls.sort_unstable();
    Ok(out)
}

fn writes_rax(factory: &mut InstructionInfoFactory, instruction: &Instruction) -> bool {
    factory
        .info(instruction)
        .used_registers()
        .iter()
        .any(|used| {
            used.register().full_register() == Register::RAX
                && matches!(
                    used.access(),
                    OpAccess::Write
                        | OpAccess::CondWrite
                        | OpAccess::ReadWrite
                        | OpAccess::ReadCondWrite
                )
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u64 = 0x1400_0000_0;
    const CATCH: usize = 0x400;
    const PROTECTED: usize = 0x314;
    const CONTINUATION: usize = PROTECTED + 7;

    fn fixture() -> Vec<u8> {
        let mut data = vec![0; 0x450];
        let mut at = |offset: usize, values: &[u32]| {
            for (i, value) in values.iter().enumerate() {
                data[offset + 4 * i..offset + 4 * i + 4].copy_from_slice(&value.to_le_bytes());
            }
        };
        at(0x100, &[0x900, 0x180]);
        at(
            0x180,
            &[FH3_MAGIC, 2, 0x1c0, 1, 0x1d0, 1, 0x1f8, 0x20, 0, 5],
        );
        at(0x1c0, &[u32::MAX, 0, u32::MAX, 0]);
        at(0x1d0, &[0, 0, 1, 1, 0x1e4]);
        at(0x1e4, &[STD_CATCH_ALL, 0, 0, CATCH as u32, 0x38]);
        at(0x1f8, &[PROTECTED as u32, 0]);
        at(0x228, &[0x900, 0x180]);
        at(
            0x250,
            &[CATCH as u32, (CATCH + CATCH_SIZE + 1) as u32, 0x220],
        );
        data[0x220..0x228].copy_from_slice(&CATCH_UNWIND_PREFIX);
        data[0x300..0x304].copy_from_slice(&[0x48, 0x83, 0xec, 0x38]);
        data[PROTECTED..PROTECTED + 7].copy_from_slice(&[0xe8, 0x77, 0, 0, 0, 0xeb, 2]);
        data[CATCH..CATCH + CATCH_PREFIX.len()].copy_from_slice(&CATCH_PREFIX);
        let lea = CATCH + CATCH_PREFIX.len();
        data[lea..lea + 3].copy_from_slice(&[0x48, 0x8d, 0x05]);
        data[lea + 3..lea + LEA_SIZE]
            .copy_from_slice(&(CONTINUATION as i32 - (lea + LEA_SIZE) as i32).to_le_bytes());
        data[lea + LEA_SIZE..CATCH + CATCH_SIZE].copy_from_slice(&CATCH_SUFFIX);
        data[CATCH + CATCH_SIZE] = 0xcc;
        data
    }

    fn parse(data: &[u8]) -> Result<(Vec<ScopeTarget>, Vec<ScopeEvidence>), &'static str> {
        let read = |rva: u64, len: u64| {
            Some((
                rva + 0x1000,
                data.get(rva as usize..rva as usize + len as usize)?,
            ))
        };
        let read_xdata = |rva: u64, len: u64| {
            if rva < 0x25c && rva.saturating_add(len) > 0x250 {
                return None;
            }
            read(rva, len)
        };
        assert!(read_xdata(0x250, 12).is_none());
        parse_scope(0x104, BASE, 0x300..0x338, read_xdata, read, |rva| {
            (rva == CATCH as u64).then(|| (0x250, 0x1250, data[0x250..0x25c].try_into().unwrap()))
        })
    }

    #[test]
    fn derives_protected_call_and_byte_backed_catch_continuation() {
        let data = fixture();
        let (targets, evidence) = parse(&data).unwrap();
        let [target] = targets.as_slice() else {
            panic!("expected one verified catch continuation");
        };
        assert_eq!(target.protected_start, BASE + PROTECTED as u64);
        assert_eq!(target.protected_end, BASE + PROTECTED as u64 + 5);
        assert_eq!(target.target, BASE + CONTINUATION as u64);
        assert_eq!(
            target.file_offset,
            (CATCH + CATCH_PREFIX.len()) as u64 + 0x1000
        );
        assert_eq!(
            target.bytes,
            data[CATCH + CATCH_PREFIX.len()..CATCH + CATCH_PREFIX.len() + LEA_SIZE]
        );
        assert!(
            evidence
                .iter()
                .any(|row| row.address == BASE + 0x250 && row.file_offset == 0x1250)
        );
        assert!(evidence.iter().all(|row| {
            let offset = (row.file_offset - 0x1000) as usize;
            row.address == BASE + offset as u64
                && data[offset..offset + row.bytes.len()] == row.bytes
        }));
    }

    #[test]
    fn rejects_changed_types_cleanup_state_and_continuation_behavior() {
        for offset in [
            0x180,
            0x1c4,
            0x1d4,
            0x1e8,
            0x1fc,
            0x228,
            0x258,
            PROTECTED + 6,
            CATCH + 16,
            CATCH + 25,
        ] {
            let mut data = fixture();
            data[offset] ^= 0x80;
            assert!(
                parse(&data).is_err(),
                "invalid byte at {offset:#x} was accepted"
            );
        }
    }

    #[test]
    fn a_synthetic_funcinfo_maps_cleanup_and_catch_callbacks() {
        const POINTER: u64 = 0x100;
        const INFO: u64 = 0x160;
        const UNWIND: u64 = 0x1a0;
        const TRIES: u64 = 0x210;
        const HANDLERS: u64 = 0x260;
        const CLEANUP: [u32; 2] = [0x1100, 0x1200];
        const CATCH: u32 = 0x1500;
        let mut data = vec![0; 0x300];
        for (rva, words) in [
            (POINTER, &[INFO as u32][..]),
            (INFO, &[FH3_MAGIC, 4, UNWIND as u32, 1, TRIES as u32, 0, 0]),
            (UNWIND, &[u32::MAX, 0, 0, 0, 1, CLEANUP[0], 2, CLEANUP[1]]),
            (TRIES, &[0, 2, 3, 1, HANDLERS as u32]),
            (HANDLERS, &[0, 0, 0, CATCH, 0]),
        ] {
            let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            data[rva as usize..][..bytes.len()].copy_from_slice(&bytes);
        }
        let read = |rva: u64, size: u64| {
            Some((0x480 + rva, data.get(rva as usize..(rva + size) as usize)?))
        };
        let is_code = |rva: u64| CLEANUP.map(u64::from).contains(&rva) || rva == u64::from(CATCH);
        let parsed = parse_general(POINTER, BASE, read, is_code).unwrap();
        assert!(!parsed.continuations_decoded);
        assert_eq!(
            parsed.unwind_actions,
            CLEANUP.map(|rva| BASE + u64::from(rva))
        );
        assert_eq!(parsed.catch_functions, [BASE + u64::from(CATCH)]);
        assert_eq!(parsed.witnesses.len(), 5);
        for (witness, (rva, size)) in parsed.witnesses.iter().zip([
            (POINTER, 4),
            (INFO, 28),
            (UNWIND, 32),
            (TRIES, 20),
            (HANDLERS, 20),
        ]) {
            let (offset, bytes) = read(rva, size).unwrap();
            assert_eq!(witness.address, BASE + rva);
            assert_eq!(witness.file_offset, offset);
            assert_eq!(witness.bytes, bytes);
        }
        assert_eq!(
            parse_general(POINTER, BASE, read, |rva| CLEANUP
                .map(u64::from)
                .contains(&rva))
            .unwrap_err(),
            "FH3 callback has no original code mapping"
        );
        let short = |rva: u64, size: u64| {
            if rva == UNWIND && size > 24 {
                return None;
            }
            read(rva, size)
        };
        assert_eq!(
            parse_general(POINTER, BASE, short, is_code).unwrap_err(),
            "FH3 unwind map is truncated"
        );
    }

    /// Hostile tables: every word of a valid FuncInfo, unwind map, try map
    /// and HandlerType array replaced by values that point outside the
    /// image, at the table itself or at a neighbour, or that overflow a
    /// count. The reader must refuse or return a bounded result.
    #[test]
    fn hostile_tables_are_refused_or_bounded() {
        const POINTER: u64 = 0x100;
        const INFO: u64 = 0x160;
        const UNWIND: u64 = 0x1a0;
        const TRIES: u64 = 0x210;
        const HANDLERS: u64 = 0x260;
        let mut valid = vec![0; 0x300];
        for (rva, words) in [
            (POINTER, &[INFO as u32][..]),
            (INFO, &[FH3_MAGIC, 4, UNWIND as u32, 1, TRIES as u32, 0, 0]),
            // States 2 and 3 name each other: a cycle nothing follows.
            (UNWIND, &[u32::MAX, 0, 0, 0, 3, 0x1100, 2, 0x1200]),
            (TRIES, &[0, 2, 3, 1, HANDLERS as u32]),
            (HANDLERS, &[0, 0, 0, 0x1500, 0]),
        ] {
            let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            valid[rva as usize..][..bytes.len()].copy_from_slice(&bytes);
        }
        let run = |data: &[u8], everything_is_code: bool| {
            let read = |rva: u64, size: u64| {
                let end = rva.checked_add(size)?;
                Some((0x480 + rva, data.get(rva as usize..end as usize)?))
            };
            let is_code = |rva: u64| everything_is_code || (0x1000..0x2000).contains(&rva);
            let parsed = parse_general(POINTER, BASE, read, is_code);
            if let Ok(parsed) = &parsed {
                assert!(
                    parsed.unwind_actions.len() + parsed.catch_functions.len() <= MAX_CALLBACKS
                );
                // The pointer, the FuncInfo and at most 256-byte pieces of
                // an unwind map of 1024 rows, a try map of 32 rows and 32
                // HandlerType arrays of 32 rows.
                assert!(parsed.witnesses.len() <= 2 + 32 + 3 + 32 * 3);
                assert!(
                    parsed
                        .witnesses
                        .iter()
                        .all(|piece| piece.bytes.len() <= WITNESS_CHUNK as usize)
                );
                assert!(
                    parsed
                        .unwind_actions
                        .iter()
                        .chain(&parsed.catch_functions)
                        .all(|address| everything_is_code
                            || (BASE + 0x1000..BASE + 0x2000).contains(address))
                );
            }
            parsed
        };
        let accepted = run(&valid, false).unwrap();
        assert_eq!(accepted.unwind_actions, [BASE + 0x1100, BASE + 0x1200]);
        assert_eq!(accepted.catch_functions, [BASE + 0x1500]);

        let hostile = [
            0,
            1,
            2,
            4,
            33,
            1025,
            POINTER as u32,
            INFO as u32,
            UNWIND as u32,
            TRIES as u32,
            HANDLERS as u32,
            0x2fc,
            0x300,
            0x1100,
            0x7fff_fffc,
            0x8000_0000,
            0xffff_fff0,
            0xffff_fffc,
            u32::MAX,
        ];
        let mut refused = 0;
        for offset in (POINTER as usize..0x280).step_by(4) {
            for value in hostile {
                for everything_is_code in [false, true] {
                    let mut data = valid.clone();
                    data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
                    refused += usize::from(run(&data, everything_is_code).is_err());
                }
            }
        }
        assert!(refused > 0);

        // Counts at and past their limits, with tables that run off the
        // mapped bytes.
        let field = |data: &mut [u8], rva: u64, index: usize, value: u32| {
            let at = rva as usize + 4 * index;
            data[at..at + 4].copy_from_slice(&value.to_le_bytes());
        };
        for (states, expected) in [
            (MAX_STATES + 1, "FH3 FuncInfo exceeds its row limits"),
            (u32::MAX, "FH3 FuncInfo exceeds its row limits"),
            (MAX_STATES, "FH3 unwind map is truncated"),
        ] {
            let mut data = valid.clone();
            field(&mut data, INFO, 1, states);
            assert_eq!(run(&data, true).unwrap_err(), expected);
        }
        for (tries, expected) in [
            (MAX_TRIES + 1, "FH3 FuncInfo exceeds its row limits"),
            (u32::MAX, "FH3 FuncInfo exceeds its row limits"),
            (MAX_TRIES, "FH3 try map is truncated"),
        ] {
            let mut data = valid.clone();
            field(&mut data, INFO, 3, tries);
            assert_eq!(run(&data, true).unwrap_err(), expected);
        }
        for catches in [0, MAX_CATCHES + 1, u32::MAX] {
            let mut data = valid.clone();
            field(&mut data, TRIES, 3, catches);
            assert_eq!(
                run(&data, true).unwrap_err(),
                "invalid FH3 try-state interval"
            );
        }
        // An unwind map at the top of the address space: the row addresses
        // do not wrap round to mapped bytes.
        let mut data = valid.clone();
        field(&mut data, INFO, 2, 0xffff_fffc);
        assert_eq!(run(&data, true).unwrap_err(), "FH3 unwind map is truncated");
        // A try map that is its own HandlerType array, and one that is the
        // FuncInfo: read as rows, refused or bounded.
        for target in [TRIES, INFO, POINTER] {
            let mut data = valid.clone();
            field(&mut data, TRIES, 4, target as u32);
            let _ = run(&data, true);
            let mut data = valid.clone();
            field(&mut data, INFO, 4, target as u32);
            let _ = run(&data, true);
        }
        // A row limit's worth of callbacks is the most one FuncInfo gives.
        let mut big = vec![0; 0x4000];
        let words = |data: &mut [u8], rva: usize, words: &[u32]| {
            for (index, word) in words.iter().enumerate() {
                data[rva + 4 * index..rva + 4 * index + 4].copy_from_slice(&word.to_le_bytes());
            }
        };
        words(&mut big, POINTER as usize, &[INFO as u32]);
        words(
            &mut big,
            INFO as usize,
            &[FH3_MAGIC, 200, 0x400, 0, 0, 0, 0],
        );
        for state in 0..200 {
            words(&mut big, 0x400 + 8 * state, &[u32::MAX, 0x1100]);
        }
        assert_eq!(
            run(&big, false).unwrap_err(),
            "FH3 FuncInfo exceeds its callback limit"
        );
    }

    /// The two-way catch funclet MSVC emits for a catch with a `return`
    /// inside it: each path loads its own continuation into RAX.
    const TWO_EXITS: [u8; 52] = [
        0x48, 0x89, 0x54, 0x24, 0x10, 0x55, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b,
        0xea, // prologue
        0x8b, 0x45, 0x20, // mov eax,[rbp+20h]
        0x83, 0xf8, 0x02, // cmp eax,2
        0x7e, 0x0f, // jle +15
        0x6b, 0xc0, 0x0b, // imul eax,eax,11
        0x89, 0x45, 0x50, // mov [rbp+50h],eax
        0x48, 0x8d, 0x05, 0x29, 0xf2, 0xff, 0xff, // lea rax,[rip-0dd7h]
        0xeb, 0x0a, // jmp +10
        0x89, 0x45, 0x40, // mov [rbp+40h],eax
        0x48, 0x8d, 0x05, 0x2c, 0xf2, 0xff, 0xff, // lea rax,[rip-0dd4h]
        0x48, 0x83, 0xc4, 0x20, 0x5d, 0xc3, // epilogue
    ];

    /// A rethrowing catch: the funclet ends in a call with both
    /// arguments null and a no-op.
    const RETHROW: [u8; 26] = [
        0x48, 0x89, 0x54, 0x24, 0x10, 0x55, 0x48, 0x83, 0xec, 0x20, 0x48, 0x8b,
        0xea, // prologue
        0x33, 0xc9, // xor ecx,ecx
        0xff, 0x55, 0x58, // call [rbp+58h]
        0x33, 0xd2, 0x33, 0xc9, // xor edx,edx; xor ecx,ecx
        0xe8, 0xfb, 0xfd, 0xff, // call rel32 (truncated below)
    ];

    #[test]
    fn a_catch_funclet_returns_each_address_its_paths_load_into_rax() {
        let exits = funclet_exits(&TWO_EXITS, 0x2080).unwrap();
        assert_eq!(exits.returns, [(0x12cb, 0x209b, 7), (0x12da, 0x20a7, 7)]);
        assert!(exits.terminal_calls.is_empty());

        let mut rethrow = RETHROW.to_vec();
        rethrow.extend([0xff, 0x90]); // the rest of the rel32, then nop
        let exits = funclet_exits(&rethrow, 0x1ff0).unwrap();
        assert!(exits.returns.is_empty());
        assert_eq!(exits.terminal_calls, [Target::Direct(0x1e06)]);
        // A trap after the call ends the path with nothing to prove.
        let mut trapped = rethrow.clone();
        trapped.push(0xcc);
        let exits = funclet_exits(&trapped, 0x1ff0).unwrap();
        assert_eq!(exits, FuncletExits::default());
    }

    #[test]
    fn a_catch_funclet_whose_return_value_is_not_a_loaded_address_is_refused() {
        let refused = |bytes: &[u8]| funclet_exits(bytes, 0x2080).unwrap_err();
        // A call between the load and the return clobbers RAX.
        let mut clobbered = TWO_EXITS[..46].to_vec();
        clobbered.extend([0xe8, 0, 0, 0, 0]);
        clobbered.extend(&TWO_EXITS[46..]);
        assert_eq!(
            refused(&clobbered),
            "FH3 catch funclet returns a value that is not a code address it loads"
        );
        // So does any write to RAX, EAX or AL.
        for write in [&[0x48, 0x8b, 0xc3][..], &[0x8b, 0xc3], &[0xb0, 1], &[0x58]] {
            let mut changed = TWO_EXITS[..46].to_vec();
            changed.extend(write);
            changed.extend(&TWO_EXITS[46..]);
            // The jump over the second path lands in the same place.
            changed[35] += write.len() as u8;
            assert_eq!(
                refused(&changed),
                "FH3 catch funclet returns a value that is not a code address it loads",
                "{write:x?}"
            );
        }
        // An indirect jump, a branch out of the funclet, an interrupt that
        // returns, and running off the end without a call.
        let mut indirect = TWO_EXITS.to_vec();
        indirect[34..36].copy_from_slice(&[0xff, 0xe1]);
        assert_eq!(
            refused(&indirect),
            "FH3 catch funclet has an unsupported transfer"
        );
        let mut out = TWO_EXITS.to_vec();
        out[35] = 0x40;
        assert_eq!(refused(&out), "FH3 catch funclet branches outside its code");
        let mut interrupt = TWO_EXITS.to_vec();
        interrupt[34..36].copy_from_slice(&[0xcd, 0x2e]);
        assert_eq!(
            refused(&interrupt),
            "FH3 catch funclet has an unsupported transfer"
        );
        assert_eq!(
            refused(&TWO_EXITS[..51]),
            "FH3 catch funclet runs off its end"
        );
        assert_eq!(
            refused(&RETHROW[..24]),
            "FH3 catch funclet has an undecodable instruction"
        );
        assert_eq!(
            refused(&[]),
            "FH3 catch funclet is empty or too long to decode"
        );
    }

    /// A parent at 0x1000..0x1100 with two try blocks, one inside a catch
    /// funclet of its own (0x2000..0x2040) whose catch continues there.
    #[test]
    fn catch_continuations_come_from_the_funclets_and_ranges_from_the_ip_map() {
        const POINTER: u64 = 0x100;
        const INFO: u64 = 0x160;
        const UNWIND: u64 = 0x1a0;
        const TRIES: u64 = 0x210;
        const HANDLERS: u64 = 0x260;
        const IP: u64 = 0x2a0;
        const TYPE: u32 = 0x3000;
        let mut data = vec![0; 0x300];
        for (rva, words) in [
            (POINTER, &[INFO as u32][..]),
            (
                INFO,
                &[FH3_MAGIC, 4, UNWIND as u32, 2, TRIES as u32, 6, IP as u32][..],
            ),
            (UNWIND, &[u32::MAX, 0, u32::MAX, 0, 1, 0, u32::MAX, 0][..]),
            // try 0: state 0, catch state 1; try 1 (in the catch): state 2.
            (
                TRIES,
                &[
                    0,
                    0,
                    1,
                    1,
                    HANDLERS as u32,
                    2,
                    2,
                    3,
                    1,
                    HANDLERS as u32 + 20,
                ][..],
            ),
            (
                HANDLERS,
                &[8, TYPE, 0x28, 0x2000, 0x38, 0x40, 0, 0, 0x2080, 0x38][..],
            ),
            (
                IP,
                &[
                    0x1000,
                    u32::MAX,
                    0x1010,
                    0,
                    0x1020,
                    u32::MAX,
                    0x2000,
                    1,
                    0x2010,
                    2,
                    0x2018,
                    1,
                ][..],
            ),
        ] {
            let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            data[rva as usize..][..bytes.len()].copy_from_slice(&bytes);
        }
        let read = |rva: u64, size: u64| {
            Some((0x480 + rva, data.get(rva as usize..(rva + size) as usize)?))
        };
        // The outer catch continues in the parent at 0x1030, the inner one
        // in the outer funclet at 0x2020.
        let lea = |at: u64, target: u64| -> Vec<u8> {
            let mut code = vec![0x48, 0x8d, 0x05];
            code.extend(((target as i64 - (at as i64 + 7)) as i32).to_le_bytes());
            code.push(0xc3);
            code
        };
        let outer = lea(0x2000, 0x1030);
        let inner = lea(0x2080, 0x2020);
        let funclets = [(0x2000, outer), (0x2080, inner)];
        let funclet = |rva: u64| {
            let (_, bytes) = funclets.iter().find(|(start, _)| *start == rva)?;
            Some(FuncletCode {
                rva,
                file_offset: 0x8000 + rva,
                bytes: bytes.as_slice(),
                witnesses: vec![ScopeEvidence {
                    address: BASE + rva,
                    file_offset: 0x8000 + rva,
                    bytes: vec![1; 12],
                }],
            })
        };
        let is_code = |rva: u64| rva == 0x2000 || rva == 0x2080;
        let decode = |owner: Range<u64>, family: &dyn Fn(u64) -> bool| {
            let mut parsed = parse_general(POINTER, BASE, read, is_code).unwrap();
            parsed.decode_continuations(BASE, owner, read, funclet, |_| None, family, 128);
            parsed
        };
        // The parent: the outer catch's continuation and its guarded range;
        // the inner one belongs to the funclet.
        let parent = decode(0x1000..0x1100, &|rva| (0x2000..0x2040).contains(&rva));
        assert!(parent.continuations_decoded, "{:?}", parent.partial);
        assert_eq!(parent.function_info_address, BASE + INFO);
        let [row] = parent.catch_continuations.as_slice() else {
            panic!("{:?}", parent.catch_continuations);
        };
        assert_eq!(row.target, BASE + 0x1030);
        assert_eq!(row.catch_function, BASE + 0x2000);
        assert_eq!(row.protected_ranges.len(), 1);
        assert_eq!(row.protected_ranges[0], BASE + 0x1010..BASE + 0x1020);
        assert_eq!(row.type_descriptor, Some(BASE + u64::from(TYPE)));
        assert_eq!(row.qualifiers, 8);
        assert_eq!(row.evidence.address, BASE + 0x2000);
        assert_eq!(row.evidence.file_offset, 0xa000);
        assert_eq!(row.evidence.bytes, funclets[0].1[..7]);
        // The IP map and the two funclet rows are witnesses.
        assert!(parent.witnesses.iter().any(|w| w.address == BASE + IP));
        assert_eq!(
            parent
                .witnesses
                .iter()
                .filter(|w| w.bytes == [1; 12])
                .count(),
            2
        );
        // The outer funclet as an owner: the inner catch, `catch (...)`,
        // guarding 0x2010..0x2018.
        let outer = decode(0x2000..0x2040, &|rva| (0x1000..0x1100).contains(&rva));
        assert!(outer.continuations_decoded, "{:?}", outer.partial);
        let [row] = outer.catch_continuations.as_slice() else {
            panic!("{:?}", outer.catch_continuations);
        };
        assert_eq!(
            (row.target, row.catch_function, row.type_descriptor),
            (BASE + 0x2020, BASE + 0x2080, None)
        );
        assert_eq!(row.protected_ranges.len(), 1);
        assert_eq!(row.protected_ranges[0], BASE + 0x2010..BASE + 0x2018);
        // A continuation in no function of this FuncInfo stays undecoded.
        let alone = decode(0x1000..0x1100, &|_| false);
        assert!(!alone.continuations_decoded);
        assert_eq!(
            alone.partial,
            ["FH3 catch continuation is outside the code of its FuncInfo"]
        );
        assert_eq!(alone.catch_continuations.len(), 1);
        // Too few witness rows left: nothing is recorded.
        let mut tight = parse_general(POINTER, BASE, read, is_code).unwrap();
        tight.decode_continuations(
            BASE,
            0x1000..0x1100,
            read,
            funclet,
            |_| None,
            |rva| (0x2000..0x2040).contains(&rva),
            2,
        );
        assert!(!tight.continuations_decoded);
        assert!(tight.catch_continuations.is_empty());
        // An IP map whose entries go backwards is refused.
        let mut backwards = data.clone();
        backwards[IP as usize + 8..IP as usize + 12].copy_from_slice(&0x0ff0_u32.to_le_bytes());
        let read_backwards = |rva: u64, size: u64| {
            Some((
                0x480 + rva,
                backwards.get(rva as usize..(rva + size) as usize)?,
            ))
        };
        let mut parsed = parse_general(POINTER, BASE, read_backwards, is_code).unwrap();
        parsed.decode_continuations(
            BASE,
            0x1000..0x1100,
            read_backwards,
            funclet,
            |_| None,
            |_| true,
            128,
        );
        assert!(!parsed.continuations_decoded);
        assert_eq!(parsed.partial, ["invalid FH3 IP-to-state entry"]);
        assert!(parsed.catch_continuations.is_empty());
    }

    #[test]
    fn a_catch_funclet_ending_in_a_call_needs_the_call_proved_to_throw() {
        const POINTER: u64 = 0x100;
        const INFO: u64 = 0x160;
        let mut data = vec![0; 0x300];
        for (rva, words) in [
            (POINTER, &[INFO as u32][..]),
            (INFO, &[FH3_MAGIC, 2, 0x1a0, 1, 0x210, 0, 0][..]),
            (0x1a0, &[u32::MAX, 0, u32::MAX, 0][..]),
            (0x210, &[0, 0, 1, 1, 0x260][..]),
            (0x260, &[0x40, 0, 0, 0x1ff0, 0x38][..]),
        ] {
            let bytes: Vec<_> = words.iter().flat_map(|word| word.to_le_bytes()).collect();
            data[rva as usize..][..bytes.len()].copy_from_slice(&bytes);
        }
        let read = |rva: u64, size: u64| {
            Some((0x480 + rva, data.get(rva as usize..(rva + size) as usize)?))
        };
        let mut rethrow = RETHROW.to_vec();
        rethrow.extend([0xff, 0x90]);
        let funclet = |rva: u64| {
            (rva == 0x1ff0).then(|| FuncletCode {
                rva,
                file_offset: rva,
                bytes: rethrow.as_slice(),
                witnesses: Vec::new(),
            })
        };
        // The proof of the throw is kept with the owner's evidence.
        let proof = ScopeEvidence {
            address: BASE + 0x3000,
            file_offset: 0x2000,
            bytes: vec![0x5a; 8],
        };
        for (throws, decoded) in [(true, true), (false, false)] {
            let mut parsed = parse_general(POINTER, BASE, read, |rva| rva == 0x1ff0).unwrap();
            parsed.decode_continuations(
                BASE,
                0x1000..0x1100,
                read,
                funclet,
                |call| (throws && call == Target::Direct(0x1e06)).then(|| vec![proof.clone()]),
                |_| false,
                128,
            );
            assert_eq!(parsed.continuations_decoded, decoded);
            assert!(parsed.catch_continuations.is_empty());
            assert_eq!(
                parsed
                    .witnesses
                    .iter()
                    .any(|w| w.address == proof.address && w.bytes == proof.bytes),
                decoded,
                "the throw proof is a witness exactly when it holds"
            );
        }
    }
}
