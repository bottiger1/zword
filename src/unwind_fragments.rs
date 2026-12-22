//! Compiler-split parts of x86-64 functions, read from DWARF call frame
//! information (`.eh_frame`).
//!
//! GCC moves the unlikely blocks of a function into a separate part
//! (`f.cold` in a symbol table; a stripped image keeps only its unwind row)
//! that the function jumps to and that jumps back into it. The part runs in
//! the function's frame, and its frame description entry (FDE) says so: its
//! rules at its first instruction already describe that frame
//! (`DW_CFA_def_cfa: rbp+16`, saved registers), where a function entered
//! by a call starts with the common information entry's (CIE's) rules, the
//! canonical frame address at `rsp+8` and the return address just below it
//! (System V psABI, "DWARF Definition"). An FDE whose first instruction
//! changes a rule before any location advance describes such a part.
//!
//! This is evidence from the image's unwind table. Rows are read as the
//! FDE encodings say (DWARF 4 §6.4.1, LSB "Exception Frames"); anything the
//! reader does not understand makes the row not a fragment.

use std::collections::{BTreeMap, BTreeSet};

/// Bytes read for one CIE or the head of one FDE.
const ENTRY_BYTES: usize = 256;
/// Bytes of one FDE whose instructions are read in full.
const MAX_FDE_BYTES: usize = 1 << 20;
/// DWARF register number of RSP on x86-64.
const RSP: u64 = 7;
/// DWARF register number of the return address column on x86-64.
const RETURN_ADDRESS: u64 = 16;

/// What the unwind table says about the code at each row's start.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UnwindFacts {
    /// Rows whose FDE describes a part entered in another function's frame,
    /// with the exclusive end of the range each covers.
    pub fragments: BTreeMap<u64, u64>,
    /// Rows whose FDE was read completely and names no language-specific
    /// data area: no exception handler or landing pad covers the range.
    pub without_handlers: BTreeSet<u64>,
    /// Rows whose CIE's own initial instructions already describe a frame
    /// entered elsewhere (a compiler gives every cold part of its functions
    /// one such CIE), with the exclusive end of the range each covers.
    /// Kept apart from `fragments`, which the graphs read.
    pub cold_parts: BTreeMap<u64, u64>,
    /// The language-specific data area of each row that names one: the
    /// exclusive end of the row's range and the LSDA's address.
    pub lsda: BTreeMap<u64, (u64, u64)>,
    /// Rows whose rules start as those of a function entered by a call: the
    /// canonical frame address at `rsp+8`, the return address below it, and
    /// no change before the first instruction.
    pub standard: BTreeSet<u64>,
    /// Every row read, with the exclusive end of its range.
    pub ranges: BTreeMap<u64, u64>,
    /// The FDE of each of those rows.
    pub entries: BTreeMap<u64, u64>,
    /// The `DW_CFA_GNU_args_size` steps of each row with a language-specific
    /// data area whose instructions state a size other than 0 or cannot be
    /// read throughout ([`args_size_steps`]). Rows not listed state 0 at
    /// every address.
    pub args_size: BTreeMap<u64, Vec<(u64, Option<u64>)>>,
}

impl UnwindFacts {
    /// The bytes of stack arguments a row's `DW_CFA_GNU_args_size` states
    /// at the `size`-byte call instruction at `address`: what the unwinder
    /// adds to the stack pointer the call leaves when it enters a landing
    /// pad of the frame (libgcc's `uw_install_context_1`, LLVM libunwind's
    /// `setIP`). Both apply the rows before the call's return address.
    ///
    /// None when that is not known: no row covers the address, the row's
    /// instructions could not be read up to it, a restored state disagrees
    /// with the one it replaces, or the size changes inside the instruction
    /// (the two unwinders stop one byte apart).
    pub(crate) fn args_size_at(&self, address: u64, size: u64) -> Option<u64> {
        let (&start, &end) = self.ranges.range(..=address).next_back()?;
        if address >= end {
            return None;
        }
        let Some(steps) = self.args_size.get(&start) else {
            return Some(0);
        };
        let after = address.checked_add(size)?;
        if steps
            .iter()
            .any(|&(from, _)| address < from && from < after)
        {
            return None;
        }
        steps
            .iter()
            .take_while(|&&(from, _)| from <= address)
            .last()
            .and_then(|&(_, bytes)| bytes)
    }
}

/// The facts of `rows` (function start, FDE address). `read(address,
/// limit)` returns up to `limit` mapped bytes at a virtual address.
pub(crate) fn facts(
    rows: &[(u64, u64)],
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> UnwindFacts {
    let mut cies: BTreeMap<u64, Option<Cie>> = BTreeMap::new();
    let mut found = UnwindFacts::default();
    for &(start, fde) in rows {
        let Some(bytes) = read(fde, ENTRY_BYTES) else {
            continue;
        };
        let Some(cie_address) = cie_of(&bytes, fde) else {
            continue;
        };
        let cie = cies
            .entry(cie_address)
            .or_insert_with(|| read(cie_address, ENTRY_BYTES).and_then(|bytes| parse_cie(&bytes)))
            .clone();
        let Some(cie) = cie else {
            continue;
        };
        let Some(entry) = parse_fde(&bytes, fde, &cie) else {
            continue;
        };
        if entry.begin != start {
            continue;
        }
        if !entry.lsda {
            found.without_handlers.insert(start);
        }
        let end = start.saturating_add(entry.range);
        if entry.range > 0 {
            if cie.standard_entry && !cie.mid_frame && !entry.mid_frame {
                found.standard.insert(start);
            }
            found.ranges.insert(start, end);
            found.entries.insert(start, fde);
        }
        if let Some(lsda) = entry.lsda_address
            && entry.range > 0
        {
            found.lsda.insert(start, (end, lsda));
        }
        if entry.lsda && entry.range > 0 {
            let whole;
            let fde_bytes = if entry.length <= bytes.len() {
                &bytes[..entry.length]
            } else {
                whole = read(fde, entry.length.min(MAX_FDE_BYTES)).unwrap_or_default();
                &whole[..whole.len().min(entry.length)]
            };
            let program = fde_bytes.get(entry.program..).unwrap_or_default();
            let steps = args_size_steps(
                cie.initial.as_deref(),
                program,
                program.len() + entry.program == entry.length,
                start,
            );
            if steps.iter().any(|&(_, bytes)| bytes != Some(0)) {
                found.args_size.insert(start, steps);
            }
        }
        if entry.mid_frame && cie.standard_entry && entry.range > 0 {
            found.fragments.insert(start, end);
        }
        if cie.mid_frame && cie.standard_entry && entry.range > 0 {
            found.cold_parts.insert(start, end);
        }
        // A row that changes its rules after nothing but no-op
        // instructions: no instruction of its own set up the frame the
        // rules then describe, so it runs in a frame entered elsewhere, a
        // cold part that starts with padding.
        if !cie.mid_frame
            && !entry.mid_frame
            && cie.standard_entry
            && entry.range > 0
            && let Some(lead) = entry.lead.filter(|&lead| lead < entry.range && lead <= 15)
            && read(start, lead as usize)
                .is_some_and(|code| code.len() as u64 == lead && only_no_ops(&code))
        {
            found.cold_parts.insert(start, end);
            found.standard.remove(&start);
        }
    }
    found
}

/// The registers the FDE at `fde` says the code of its row saves
/// (`DW_CFA_offset`), each with the address its rule starts at. The common
/// entry's own rules describe the frame a row starts in, no store of its.
/// The canonical frame address is the entry stack pointer plus 8, whatever
/// register the rules count it from. `None` for an entry not read whole.
pub(crate) fn register_saves(
    fde: u64,
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Vec<crate::register_saves::RegisterSave>> {
    let head = read(fde, ENTRY_BYTES)?;
    let cie = parse_cie(&read(cie_of(&head, fde)?, ENTRY_BYTES)?)?;
    if !cie.standard_entry {
        return None;
    }
    let entry = parse_fde(&head, fde, &cie)?;
    let whole;
    let bytes = if entry.length <= head.len() {
        &head[..entry.length]
    } else if entry.length <= MAX_FDE_BYTES {
        whole = read(fde, entry.length)?;
        whole.get(..entry.length)?
    } else {
        return None;
    };
    let program = bytes.get(entry.program..)?;
    let mut saves = Vec::new();
    let mut location = entry.begin;
    let mut cursor = Cursor {
        bytes: program,
        at: 0,
    };
    let mut save = |register: u64, factored: i64, done: u64| -> Option<()> {
        if let Some(register) = crate::register_saves::dwarf_register(register) {
            saves.push(crate::register_saves::RegisterSave {
                register,
                offset: factored.checked_mul(-8)?.checked_add(8)?,
                done,
            });
        }
        Some(())
    };
    while cursor.at < program.len() {
        let opcode = cursor.u8()?;
        match opcode {
            op if op & 0xc0 == 0x40 => location = location.checked_add(u64::from(op & 0x3f))?,
            0x02 => location = location.checked_add(u64::from(cursor.u8()?))?,
            0x03 => {
                let low = u64::from(cursor.u8()?);
                location = location.checked_add(low | u64::from(cursor.u8()?) << 8)?;
            }
            0x04 => location = location.checked_add(u64::from(cursor.u32()?))?,
            op if op & 0xc0 == 0x80 => {
                let factored = i64::try_from(cursor.uleb()?).ok()?;
                save(u64::from(op & 0x3f), factored, location)?;
            }
            0x05 => {
                let register = cursor.uleb()?;
                save(register, i64::try_from(cursor.uleb()?).ok()?, location)?;
            }
            0x11 => {
                let register = cursor.uleb()?;
                save(register, cursor.sleb()?, location)?;
            }
            op if op & 0xc0 == 0xc0 => {}
            0x00 | 0x0a | 0x0b | 0x2d => {}
            0x09 | 0x0c | 0x14 | 0x2f => {
                cursor.uleb()?;
                cursor.uleb()?;
            }
            0x06 | 0x07 | 0x08 | 0x0d | 0x0e | 0x2e => {
                cursor.uleb()?;
            }
            0x12 | 0x15 => {
                cursor.uleb()?;
                cursor.sleb()?;
            }
            0x13 => {
                cursor.sleb()?;
            }
            0x0f => cursor.at = cursor.uleb_span()?,
            0x10 | 0x16 => {
                cursor.uleb()?;
                cursor.at = cursor.uleb_span()?;
            }
            _ => return None,
        }
    }
    (cursor.at == program.len()).then_some(saves)
}

/// Where each FDE of an x86-64 ELF image stands in `.eh_frame`, in an image
/// whose order there is the order of the compiler's output (see
/// [`crate::image::Image::elf_x64_unwind_order`]).
///
/// gcc writes a function and the part it moved out of it (`f.cold`) one
/// right after the other: the section switch in the middle of the function's
/// output ends the one FDE and starts the other, and nothing else is put out
/// between. A function has one such part at most. The assembler writes the
/// FDEs in the order the source starts them, whichever sections the code
/// goes to, and GNU ld keeps the order of an object's FDEs; it may only drop
/// some. So the FDE next to a function's, on one side or the other, is the
/// only one that can describe the rest of that function.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct UnwindOrder {
    /// Start, exclusive end and place of each FDE, ascending. No two
    /// overlap; one of no bytes may have the start of another.
    rows: Vec<(u64, u64, u32)>,
}

impl UnwindOrder {
    /// The order of the FDEs of the whole `.eh_frame` section in `bytes`,
    /// at `address`. None when any entry is not understood, when two FDEs
    /// overlap, or when the entries look as a linker other than GNU ld
    /// writes them: gold, lld and mold put each CIE's FDEs together behind
    /// it, or all CIEs first, where GNU ld leaves each object's FDEs in
    /// their order and points them back to an equal earlier CIE.
    pub(crate) fn read(bytes: &[u8], address: u64) -> Option<Self> {
        let mut cies: BTreeMap<u64, Cie> = BTreeMap::new();
        let mut rows = Vec::new();
        let (mut at, mut latest) = (0_usize, 0);
        // A CIE that follows an FDE, and an FDE that follows another CIE
        // than its own, a later one.
        let (mut mixed, mut back) = (false, false);
        while at < bytes.len() {
            let entry = &bytes[at..];
            let length = u32::from_le_bytes(entry.get(..4)?.try_into().ok()?);
            if length == 0 {
                // The terminator: nothing but padding may follow it.
                if entry.iter().any(|byte| *byte != 0) {
                    return None;
                }
                break;
            }
            let end = (length as usize).checked_add(4)?;
            if length == u32::MAX || end < 8 {
                return None;
            }
            let entry = entry.get(..end)?;
            let here = address.checked_add(at as u64)?;
            if entry[4..8] == [0; 4] {
                mixed |= !rows.is_empty();
                cies.insert(here, parse_cie(entry)?);
                latest = here;
            } else {
                let cie = cie_of(entry, here)?;
                back |= mixed && cie != latest;
                let fde = parse_fde(entry, here, cies.get(&cie)?)?;
                let place = u32::try_from(rows.len()).ok()?;
                rows.push((fde.begin, fde.begin.checked_add(fde.range)?, place));
            }
            at += end;
        }
        if cies.len() > 1 && !back {
            return None;
        }
        rows.sort_unstable();
        rows.windows(2)
            .all(|pair| pair[0].1 <= pair[1].0)
            .then_some(Self { rows })
    }

    /// The FDEs that start at `address` or cover it.
    fn at(&self, address: u64) -> impl Iterator<Item = &(u64, u64, u32)> {
        let after = self.rows.partition_point(|row| row.0 <= address);
        self.rows[..after]
            .iter()
            .rev()
            .take_while(move |row| row.0 == address || row.1 > address)
    }

    /// Whether the code at `from` and that at `target` are proven not to be
    /// parts of one function, where the first jumps to the second. None of
    /// the FDEs at the target is that of the jump or the one after it, which
    /// may be its function's cold part. The one before may be the function
    /// whose cold part jumps; it is not where its code never enters the
    /// part: `may_enter(first, second)` says whether the code of one range
    /// may go to the other. A target without an FDE is no part either: gcc
    /// gives both parts of a function one, or neither.
    pub(crate) fn apart(
        &self,
        from: u64,
        target: u64,
        mut may_enter: impl FnMut((u64, u64), (u64, u64)) -> bool,
    ) -> bool {
        let mut covered = false;
        for own in self.at(from) {
            covered = true;
            for other in self.at(target) {
                if other.2 == own.2
                    || other.2 == own.2 + 1
                    || other.2 + 1 == own.2 && may_enter((other.0, other.1), (own.0, own.1))
                {
                    return false;
                }
            }
        }
        covered
    }
}

/// The parts of an FDE this module reads.
struct Fde {
    begin: u64,
    range: u64,
    /// A nonzero language-specific data area pointer.
    lsda: bool,
    /// Its address, when its encoding is absolute or pc-relative.
    lsda_address: Option<u64>,
    /// A rule changes at the first address, before any location advance,
    /// other than a restatement of the entry CFA offset.
    mid_frame: bool,
    /// The first instruction is a location advance by this many bytes,
    /// and a rule changes right after it.
    lead: Option<u64>,
    /// Bytes of the whole entry, its length field included.
    length: usize,
    /// Where its instructions start in those bytes.
    program: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cie {
    /// The `R` augmentation's pointer encoding.
    pointer_encoding: u8,
    /// The `L` augmentation's LSDA pointer encoding, when present.
    lsda_encoding: Option<u8>,
    /// Whether the augmentation starts with `z` (an augmentation data
    /// length precedes the FDE's instructions).
    has_length: bool,
    /// The CIE's own initial instructions leave the entry state: the CFA
    /// at rsp+8 and the return address at CFA-8.
    standard_entry: bool,
    /// After the entry state, the CIE's initial instructions change a rule
    /// (other than restating the entry CFA): an FDE under it starts in a
    /// frame entered elsewhere.
    mid_frame: bool,
    /// Its initial instructions; none when the read cut them off.
    initial: Option<Vec<u8>>,
}

struct Cursor<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Cursor<'_> {
    fn u8(&mut self) -> Option<u8> {
        let byte = *self.bytes.get(self.at)?;
        self.at += 1;
        Some(byte)
    }

    fn u32(&mut self) -> Option<u32> {
        let end = self.at.checked_add(4)?;
        let raw = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(u32::from_le_bytes(raw.try_into().ok()?))
    }

    /// An unsigned LEB128 integer; none when it is truncated or does not
    /// fit 64 bits (the shared reader refuses both, it never cuts a value).
    fn uleb(&mut self) -> Option<u64> {
        let (value, length) = crate::leb128::uleb64(self.bytes.get(self.at..)?).ok()?;
        self.at += length;
        Some(value)
    }

    fn sleb(&mut self) -> Option<i64> {
        let (value, length) = crate::leb128::sleb64(self.bytes.get(self.at..)?).ok()?;
        self.at += length;
        Some(value)
    }

    /// An unsigned LEB128 length, and the position that many bytes on. None
    /// when the length does not fit the address space: a wrapped end would
    /// be a position inside the record.
    fn uleb_span(&mut self) -> Option<usize> {
        let length = usize::try_from(self.uleb()?).ok()?;
        self.at.checked_add(length)
    }

    fn skip(&mut self, count: usize) -> Option<()> {
        let end = self.at.checked_add(count)?;
        (end <= self.bytes.len()).then(|| self.at = end)
    }
}

/// The address of the CIE an FDE at `address` refers to.
fn cie_of(bytes: &[u8], address: u64) -> Option<u64> {
    let mut cursor = Cursor { bytes, at: 0 };
    let length = cursor.u32()?;
    if length == 0 || length == u32::MAX {
        return None;
    }
    let pointer = cursor.u32()?;
    if pointer == 0 {
        return None; // a CIE, not an FDE
    }
    address.checked_add(4)?.checked_sub(u64::from(pointer))
}

fn parse_cie(bytes: &[u8]) -> Option<Cie> {
    let mut cursor = Cursor { bytes, at: 0 };
    let length = cursor.u32()?;
    if length == 0 || length == u32::MAX || cursor.u32()? != 0 {
        return None;
    }
    let end = 4 + length as usize;
    let version = cursor.u8()?;
    if !matches!(version, 1 | 3) {
        return None;
    }
    let mut augmentation = Vec::new();
    loop {
        match cursor.u8()? {
            0 => break,
            byte => augmentation.push(byte),
        }
    }
    let code_align = cursor.uleb()?;
    let data_align = cursor.sleb()?;
    let return_column = if version == 1 {
        u64::from(cursor.u8()?)
    } else {
        cursor.uleb()?
    };
    if code_align != 1 || data_align != -8 || return_column != RETURN_ADDRESS {
        return None;
    }
    let mut pointer_encoding = 0;
    let mut lsda_encoding = None;
    let has_length = augmentation.first() == Some(&b'z');
    if has_length {
        let data_end = cursor.uleb_span()?;
        for &letter in &augmentation[1..] {
            match letter {
                b'R' => pointer_encoding = cursor.u8()?,
                b'L' => lsda_encoding = Some(cursor.u8()?),
                b'P' => {
                    let encoding = cursor.u8()?;
                    cursor.skip(pointer_size(encoding)?)?;
                }
                b'S' => {}
                _ => return None,
            }
        }
        cursor.at = data_end;
    } else if !augmentation.is_empty() {
        return None;
    }
    // The CIE's own initial instructions: the common entry state is
    // `DW_CFA_def_cfa: rsp+8` and `DW_CFA_offset: r16 at cfa-8`.
    let instructions = bytes.get(cursor.at..end.min(bytes.len()))?;
    const ENTRY: [u8; 5] = [0x0c, RSP as u8, 8, 0x80 | RETURN_ADDRESS as u8, 1];
    let standard_entry = instructions.starts_with(&ENTRY);
    let mid_frame = standard_entry && changes_a_rule(&instructions[ENTRY.len()..]);
    let initial = (end <= bytes.len()).then(|| instructions.to_vec());
    Some(Cie {
        pointer_encoding,
        lsda_encoding,
        has_length,
        standard_entry,
        mid_frame,
        initial,
    })
}

/// Whether `code` is a sequence of x86 no-op instructions: `nop`
/// (0x90, also with 0x66 prefixes) and the multi-byte `nop` forms
/// (`0f 1f /0`, with 0x66 prefixes) whose ModRM addressing this reads.
fn only_no_ops(code: &[u8]) -> bool {
    let mut at = 0;
    while at < code.len() {
        let mut next = at;
        while code.get(next) == Some(&0x66) {
            next += 1;
        }
        match code.get(next) {
            Some(0x90) => at = next + 1,
            Some(0x0f) if code.get(next + 1) == Some(&0x1f) => {
                let Some(&modrm) = code.get(next + 2) else {
                    return false;
                };
                if modrm & 0x38 != 0 {
                    return false;
                }
                let mode = modrm >> 6;
                let sib = mode != 3 && modrm & 7 == 4;
                let displacement = match mode {
                    0 if modrm & 7 == 5 => 4,
                    0 if sib && code.get(next + 3).is_some_and(|sib| sib & 7 == 5) => 4,
                    1 => 1,
                    2 => 4,
                    _ => 0,
                };
                at = next + 3 + usize::from(sib) + displacement;
                if at > code.len() {
                    return false;
                }
            }
            _ => return false,
        }
    }
    !code.is_empty()
}

/// Whether CIE initial instructions after the entry state change a rule
/// at the first address: anything but a no-op or a restatement of the
/// entry CFA. An instruction this reader cannot step over counts as a
/// change only when it is not a location advance (which would apply later).
fn changes_a_rule(instructions: &[u8]) -> bool {
    let mut cursor = Cursor {
        bytes: instructions,
        at: 0,
    };
    while let Some(opcode) = cursor.u8() {
        match opcode {
            0x00 => {} // DW_CFA_nop
            // DW_CFA_def_cfa_offset: 8 restates the entry CFA.
            0x0e => match cursor.uleb() {
                Some(8) => {}
                Some(_) => return true,
                None => return false,
            },
            // DW_CFA_def_cfa: rsp+8 restates it too.
            0x0c => match (cursor.uleb(), cursor.uleb()) {
                (Some(RSP), Some(8)) => {}
                (Some(_), Some(_)) => return true,
                _ => return false,
            },
            // A location advance: the rules that follow apply later.
            op if op & 0xc0 == 0x40 => return false,
            0x01..=0x04 => return false,
            _ => return true,
        }
    }
    false
}

/// Bytes of an encoded pointer, by its DW_EH_PE format (low nibble).
fn pointer_size(encoding: u8) -> Option<usize> {
    match encoding & 0x0f {
        0x00 => Some(8), // absptr on a 64-bit target
        0x02 | 0x0a => Some(2),
        0x03 | 0x0b => Some(4),
        0x04 | 0x0c => Some(8),
        _ => None,
    }
}

/// The FDE at `address`, read under its CIE.
fn parse_fde(bytes: &[u8], address: u64, cie: &Cie) -> Option<Fde> {
    let mut cursor = Cursor { bytes, at: 0 };
    let length = cursor.u32()? as usize;
    cursor.u32()?;
    let end = 4 + length;
    let encoding = cie.pointer_encoding;
    let field = address.checked_add(cursor.at as u64)?;
    let size = pointer_size(encoding)?;
    let raw = bytes.get(cursor.at..cursor.at.checked_add(size)?)?;
    let value: i64 = match encoding & 0x0f {
        0x03 => i64::from(u32::from_le_bytes(raw.try_into().ok()?)),
        0x0b => i64::from(i32::from_le_bytes(raw.try_into().ok()?)),
        0x00 | 0x04 | 0x0c => i64::from_le_bytes(raw.try_into().ok()?),
        _ => return None,
    };
    cursor.skip(size)?;
    let begin = match encoding & 0x70 {
        0x00 => value as u64,
        0x10 => field.checked_add_signed(value)?,
        _ => return None,
    };
    let raw = bytes.get(cursor.at..cursor.at.checked_add(size)?)?;
    let range = match encoding & 0x0f {
        0x03 | 0x0b => u64::from(u32::from_le_bytes(raw.try_into().ok()?)),
        _ => u64::from_le_bytes(raw.try_into().ok()?),
    };
    cursor.skip(size)?;
    let mut lsda = false;
    let mut lsda_address = None;
    if cie.has_length {
        let data_end = cursor.uleb_span()?;
        if let Some(lsda_encoding) = cie.lsda_encoding
            && lsda_encoding != 0xff
        {
            let width = pointer_size(lsda_encoding)?;
            let raw = bytes.get(cursor.at..cursor.at.checked_add(width)?)?;
            lsda = raw.iter().any(|&byte| byte != 0);
            let field = address.checked_add(cursor.at as u64)?;
            let value: Option<i64> = match lsda_encoding & 0x0f {
                0x03 => Some(i64::from(u32::from_le_bytes(raw.try_into().ok()?))),
                0x0b => Some(i64::from(i32::from_le_bytes(raw.try_into().ok()?))),
                0x00 | 0x04 | 0x0c => Some(i64::from_le_bytes(raw.try_into().ok()?)),
                _ => None,
            };
            lsda_address = value
                .filter(|_| lsda)
                .and_then(|value| match lsda_encoding & 0xf0 {
                    0x00 => Some(value as u64),
                    0x10 => field.checked_add_signed(value),
                    _ => None,
                });
        }
        cursor.at = data_end;
    } else if cie.lsda_encoding.is_some() {
        return None;
    }
    let program = cursor.at;
    // The first instruction that is not a no-op.
    let mut mid_frame = false;
    let mut advanced = None;
    while cursor.at < end.min(bytes.len()) {
        let opcode = cursor.u8()?;
        mid_frame = match opcode {
            0x00 => continue, // DW_CFA_nop
            // DW_CFA_advance_loc, DW_CFA_set_loc, DW_CFA_advance_loc1/2/4:
            // the first rule change, if any, applies after the start.
            op if op & 0xc0 == 0x40 => {
                advanced = Some(u64::from(op & 0x3f));
                false
            }
            0x02 => {
                advanced = Some(u64::from(cursor.u8()?));
                false
            }
            0x01 | 0x03 | 0x04 => false,
            // A def_cfa_offset that only restates the entry offset.
            0x0e => cursor.uleb()? != 8,
            // Any other instruction changes a rule at the first address:
            // def_cfa (0x0c), def_cfa_register (0x0d), offset (0x80 | reg)
            // and the rest.
            _ => true,
        };
        break;
    }
    // A first advance after which a rule changes at once.
    let lead = advanced.filter(|&delta| {
        delta > 0
            && bytes
                .get(cursor.at..end.min(bytes.len()))
                .is_some_and(changes_a_rule)
    });
    Some(Fde {
        begin,
        range,
        lsda,
        lsda_address,
        mid_frame,
        lead,
        length: end,
        program,
    })
}

/// The `DW_CFA_GNU_args_size` value in effect from each address on, for a
/// row starting at `begin` whose CIE has the initial instructions
/// `initial` (none: not read in full) and whose own are `program`
/// (`complete`: read to the entry's end). Ascending by address; the first step is at `begin`. None from the
/// address where the value stops being known:
///
/// - an instruction this reader cannot step over, `DW_CFA_set_loc`, or
///   instructions cut off by the read;
/// - `DW_CFA_restore_state` to a state whose size differs: libgcc keeps the
///   size outside the remembered state, LLVM libunwind restores it.
fn args_size_steps(
    initial: Option<&[u8]>,
    program: &[u8],
    complete: bool,
    begin: u64,
) -> Vec<(u64, Option<u64>)> {
    let Some(initial) = initial else {
        return vec![(begin, None)];
    };
    let mut steps = vec![(begin, Some(0))];
    let mut size = Some(0);
    let mut location = begin;
    let mut remembered: Vec<Option<u64>> = Vec::new();
    // A step that changes the value at `location`, replacing one made at
    // the same address.
    let set = |steps: &mut Vec<(u64, Option<u64>)>, location: u64, size: Option<u64>| {
        if steps
            .last()
            .is_some_and(|last| last.1 != size && last.0 == location)
        {
            steps.pop();
        }
        if steps.last().is_none_or(|last| last.1 != size) {
            steps.push((location, size));
        }
    };
    for (bytes, own) in [(initial, false), (program, true)] {
        let mut cursor = Cursor { bytes, at: 0 };
        let read = (|| -> Option<()> {
            while cursor.at < bytes.len() {
                let opcode = cursor.u8()?;
                let delta = match opcode {
                    op if op & 0xc0 == 0x40 => u64::from(op & 0x3f),
                    0x02 => u64::from(cursor.u8()?),
                    0x03 => {
                        let raw = bytes.get(cursor.at..cursor.at.checked_add(2)?)?;
                        cursor.at += 2;
                        u64::from(u16::from_le_bytes(raw.try_into().ok()?))
                    }
                    0x04 => u64::from(cursor.u32()?),
                    _ => {
                        match opcode {
                            op if op & 0xc0 == 0x80 => {
                                cursor.uleb()?;
                            }
                            op if op & 0xc0 == 0xc0 => {}
                            0x00 | 0x2d => {}
                            0x05 | 0x09 | 0x0c | 0x14 | 0x2f => {
                                cursor.uleb()?;
                                cursor.uleb()?;
                            }
                            0x06 | 0x07 | 0x08 | 0x0d | 0x0e => {
                                cursor.uleb()?;
                            }
                            0x11 | 0x12 | 0x15 => {
                                cursor.uleb()?;
                                cursor.sleb()?;
                            }
                            0x13 => {
                                cursor.sleb()?;
                            }
                            0x0f => {
                                cursor.at = cursor.uleb_span()?;
                            }
                            0x10 | 0x16 => {
                                cursor.uleb()?;
                                cursor.at = cursor.uleb_span()?;
                            }
                            0x0a => remembered.push(size),
                            0x0b => {
                                let restored = remembered.pop()?;
                                if restored != size {
                                    size = None;
                                    set(&mut steps, location, size);
                                }
                            }
                            0x2e => {
                                size = Some(cursor.uleb()?);
                                set(&mut steps, location, size);
                            }
                            _ => return None,
                        }
                        if cursor.at > bytes.len() {
                            return None;
                        }
                        continue;
                    }
                };
                if !own {
                    return None;
                }
                location = location.checked_add(delta)?;
            }
            Some(())
        })();
        if read.is_none() || (own && !complete) {
            set(&mut steps, location, None);
            return steps;
        }
    }
    steps
}

#[cfg(test)]
mod leb_tests {
    use super::Cursor;

    #[test]
    fn a_uleb_that_does_not_fit_64_bits_is_refused() {
        // Finding 2-L12: the tenth byte carries bit 63 only; 0x7f there used
        // to be cut down to its lowest bit and returned as a value.
        let bytes = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f];
        assert_eq!(
            Cursor {
                bytes: &bytes,
                at: 0
            }
            .uleb(),
            None
        );
        let max = [0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x01];
        assert_eq!(Cursor { bytes: &max, at: 0 }.uleb(), Some(u64::MAX));
        // Eleven bytes, truncated input.
        let long = [0x80; 11];
        assert_eq!(
            Cursor {
                bytes: &long,
                at: 0
            }
            .uleb(),
            None
        );
        assert_eq!(
            Cursor {
                bytes: &[0x80],
                at: 0
            }
            .uleb(),
            None
        );
        // The position moves past exactly the integer read, and not at all
        // on a refusal.
        let mut cursor = Cursor {
            bytes: &[0x88, 0x01, 0x78, 0xff],
            at: 0,
        };
        assert_eq!(cursor.uleb(), Some(0x88));
        assert_eq!(cursor.sleb(), Some(-8));
        assert_eq!((cursor.sleb(), cursor.at), (None, 3));
    }

    #[test]
    fn a_length_that_wraps_the_position_is_refused() {
        // Finding 2-L8: `at + length` wrapped in release builds and left
        // the position inside the record.
        let mut bytes = vec![0xff; 9];
        bytes.push(0x01);
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        assert_eq!(cursor.uleb_span(), None);
        let mut cursor = Cursor {
            bytes: &[0x03, 0, 0, 0],
            at: 0,
        };
        assert_eq!(cursor.uleb_span(), Some(4));
        assert_eq!(
            Cursor {
                bytes: &[0; 8],
                at: usize::MAX - 1
            }
            .u32(),
            None
        );
        assert_eq!(
            Cursor {
                bytes: &[0; 8],
                at: 2
            }
            .skip(usize::MAX),
            None
        );
        assert_eq!(super::cie_of(&[8, 0, 0, 0, 1, 0, 0, 0], u64::MAX - 1), None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A CIE as GCC writes it: version 1, "zR", code alignment 1, data
    /// alignment -8, return column 16, pcrel|sdata4, def_cfa rsp+8,
    /// offset r16 at cfa-8.
    fn cie() -> Vec<u8> {
        let body = [
            0, 0, 0, 0, // CIE id
            1, b'z', b'R', 0, 1, 0x78, 16, 1, 0x1b, // version .. augmentation data
            0x0c, 7, 8, 0x90, 1, 0, 0, // def_cfa rsp+8; offset r16 cfa-8; nops
        ];
        let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
        bytes.extend(body);
        bytes
    }

    /// An FDE at `address` for `[begin, begin + range)` whose CIE is at
    /// `cie`, with `instructions`.
    fn fde(address: u64, cie: u64, begin: u64, range: u32, instructions: &[u8]) -> Vec<u8> {
        let mut body = ((address + 4 - cie) as u32).to_le_bytes().to_vec();
        let field = address + 8;
        body.extend(((begin as i64 - field as i64) as i32).to_le_bytes());
        body.extend(range.to_le_bytes());
        body.push(0); // augmentation data length
        body.extend(instructions);
        let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
        bytes.extend(body);
        bytes
    }

    /// `push rbp; push rbx; sub rsp,18h; ...; mov [rsp+8],r12`, the rule of
    /// each save from the instruction after it on, and a cold part whose
    /// rules hold from its start: its code stores nothing before.
    #[test]
    fn saves_are_the_registers_the_rules_give_a_slot() {
        let save = |register: &str, offset, done| crate::register_saves::RegisterSave {
            register: register.to_owned(),
            offset,
            done,
        };
        let saves = |instructions: &[u8]| {
            let (cie, fde) = (cie(), fde(0x1100, 0x1000, 0x2000, 0x80, instructions));
            register_saves(0x1100, |at, limit| {
                let (start, bytes) = if at >= 0x1100 {
                    (0x1100, &fde)
                } else {
                    (0x1000, &cie)
                };
                let from = bytes.get((at - start) as usize..)?;
                Some(from[..limit.min(from.len())].to_vec())
            })
        };
        assert_eq!(
            saves(&[
                0x41, 0x0e, 16, 0x86, 2, // advance 1; cfa +16; rbp at cfa-16
                0x41, 0x0e, 24, 0x83, 3, // advance 1; cfa +24; rbx at cfa-24
                0x44, 0x0e, 48, // advance 4; cfa +48
                0x02, 0x50, 0x8c, 5, // advance 0x50; r12 at cfa-40
                0x0a, 0xc3, 0x0b, 0, // remember; restore rbx; restore state
            ]),
            Some(vec![
                save("rbp", -8, 0x2001),
                save("rbx", -16, 0x2002),
                save("r12", -32, 0x2056),
            ])
        );
        assert_eq!(saves(&[0x83, 3]), Some(vec![save("rbx", -16, 0x2000)]));
        // An operation of no known meaning, and one cut short.
        assert_eq!(saves(&[0x83, 3, 0x3f]), None);
        assert_eq!(saves(&[0x83, 3, 0x02]), None);
    }

    #[test]
    fn a_part_entered_in_another_frame_is_a_fragment_and_a_function_is_not() {
        let cie_at = 0x1000;
        // GCC's cold part: def_cfa rbp+16 and saved registers at once.
        let cold = fde(
            0x1100,
            cie_at,
            0x4000,
            0x22,
            &[0x0c, 6, 16, 0x83, 4, 0x86, 2],
        );
        // An ordinary function: advance 1, then def_cfa_offset 16.
        let normal = fde(0x1200, cie_at, 0x5000, 0x40, &[0x41, 0x0e, 16, 0x86, 2]);
        // An entry that only restates the entry CFA offset.
        let restated = fde(0x1300, cie_at, 0x6000, 0x10, &[0x0e, 8]);
        let read = |address: u64, _limit: usize| -> Option<Vec<u8>> {
            match address {
                0x1000 => Some(cie()),
                0x1100 => Some(cold.clone()),
                0x1200 => Some(normal.clone()),
                0x1300 => Some(restated.clone()),
                _ => None,
            }
        };
        let found = facts(
            &[(0x4000, 0x1100), (0x5000, 0x1200), (0x6000, 0x1300)],
            read,
        );
        assert_eq!(found.standard, BTreeSet::from([0x5000, 0x6000]));
        assert_eq!(
            found.fragments.into_iter().collect::<Vec<_>>(),
            vec![(0x4000, 0x4022)]
        );
        // "zR" names no LSDA: no row has a handler.
        assert_eq!(
            found.without_handlers.into_iter().collect::<Vec<_>>(),
            vec![0x4000, 0x5000, 0x6000]
        );
        assert!(found.cold_parts.is_empty() && found.lsda.is_empty());
    }

    #[test]
    fn a_row_whose_rules_change_after_a_no_op_is_a_cold_part() {
        let cie_at = 0x1000;
        // advance 1; def_cfa rbp+16; rbx at cfa-56: after one `nop` the
        // rules describe a frame no instruction of the row set up.
        let after_nop = fde(0x1100, cie_at, 0x4000, 0x30, &[0x41, 0x0c, 6, 16, 0x83, 7]);
        // The same rules after `push rbp`: an ordinary prologue.
        let after_push = fde(0x1200, cie_at, 0x5000, 0x30, &[0x41, 0x0c, 6, 16, 0x83, 7]);
        // advance 4 over `nopl 0(rax)`; def_cfa_offset 64.
        let long_nop = fde(0x1300, cie_at, 0x6000, 0x30, &[0x44, 0x0e, 64]);
        // advance 1 over a `nop`, then another advance: no change at once.
        let later = fde(0x1400, cie_at, 0x7000, 0x30, &[0x41, 0x41, 0x0e, 16]);
        let read = |address: u64, limit: usize| -> Option<Vec<u8>> {
            let code: &[u8] = match address {
                0x1000 => return Some(cie()),
                0x1100 => return Some(after_nop.clone()),
                0x1200 => return Some(after_push.clone()),
                0x1300 => return Some(long_nop.clone()),
                0x1400 => return Some(later.clone()),
                0x4000 | 0x7000 => &[0x90, 0x48, 0x89, 0xc3],
                0x5000 => &[0x55, 0x48, 0x89, 0xe5],
                0x6000 => &[0x0f, 0x1f, 0x40, 0x00, 0x48, 0x89, 0xc3],
                _ => return None,
            };
            Some(code[..limit.min(code.len())].to_vec())
        };
        let found = facts(
            &[
                (0x4000, 0x1100),
                (0x5000, 0x1200),
                (0x6000, 0x1300),
                (0x7000, 0x1400),
            ],
            read,
        );
        assert_eq!(found.standard, BTreeSet::from([0x5000, 0x7000]));
        assert_eq!(
            found.cold_parts.into_iter().collect::<Vec<_>>(),
            vec![(0x4000, 0x4030), (0x6000, 0x6030)]
        );
        assert!(found.fragments.is_empty());
        assert!(only_no_ops(&[0x66, 0x0f, 0x1f, 0x44, 0x00, 0x00]));
        assert!(only_no_ops(&[0x0f, 0x1f, 0x84, 0x00, 0, 0, 0, 0]));
        assert!(!only_no_ops(&[0x0f, 0x1f]));
        assert!(!only_no_ops(&[0x0f, 0x1f, 0x48, 0x00]));
        assert!(!only_no_ops(&[]));
    }

    /// A "zLR" CIE whose initial instructions go on past the entry state,
    /// as a compiler writes one for the cold parts of its functions:
    /// `extra` follows def_cfa rsp+8 and offset r16 at cfa-8.
    fn cold_cie(extra: &[u8]) -> Vec<u8> {
        let mut body = vec![
            0, 0, 0, 0, // CIE id
            1, b'z', b'L', b'R', 0, 1, 0x78, 16, 2, 0x1b,
            0x1b, // LSDA and pointers pcrel|sdata4
            0x0c, 7, 8, 0x90, 1,
        ];
        body.extend_from_slice(extra);
        let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
        bytes.extend(body);
        bytes
    }

    /// An FDE under a "zLR" CIE with the LSDA at `lsda` (0 for none).
    fn fde_with_lsda(address: u64, cie: u64, begin: u64, range: u32, lsda: u64) -> Vec<u8> {
        fde_with_program(address, cie, begin, range, lsda, &[])
    }

    /// As `fde_with_lsda`, with `instructions`.
    fn fde_with_program(
        address: u64,
        cie: u64,
        begin: u64,
        range: u32,
        lsda: u64,
        instructions: &[u8],
    ) -> Vec<u8> {
        let mut body = ((address + 4 - cie) as u32).to_le_bytes().to_vec();
        let field = address + 8;
        body.extend(((begin as i64 - field as i64) as i32).to_le_bytes());
        body.extend(range.to_le_bytes());
        body.push(4);
        let field = address + 17;
        let pointer = if lsda == 0 {
            0
        } else {
            (lsda as i64 - field as i64) as i32
        };
        body.extend(pointer.to_le_bytes());
        body.extend(instructions);
        let mut bytes = (body.len() as u32).to_le_bytes().to_vec();
        bytes.extend(body);
        bytes
    }

    #[test]
    fn rows_under_a_cie_that_starts_mid_frame_are_cold_parts_with_their_lsda() {
        // def_cfa rbp+16, rbx at cfa-56: every row under it is a part.
        let cold = cold_cie(&[0x0c, 6, 16, 0x83, 7, 0]);
        // Only restating the entry CFA: an ordinary CIE.
        let plain = cold_cie(&[0x0e, 8, 0x0c, 7, 8, 0]);
        let part = fde_with_lsda(0x1100, 0x1000, 0x4000, 0x30, 0x9000);
        let function = fde_with_lsda(0x1200, 0x1080, 0x5000, 0x40, 0x9100);
        let bare = fde_with_lsda(0x1300, 0x1080, 0x6000, 0x10, 0);
        let read = |address: u64, _limit: usize| -> Option<Vec<u8>> {
            match address {
                0x1000 => Some(cold.clone()),
                0x1080 => Some(plain.clone()),
                0x1100 => Some(part.clone()),
                0x1200 => Some(function.clone()),
                0x1300 => Some(bare.clone()),
                _ => None,
            }
        };
        let found = facts(
            &[(0x4000, 0x1100), (0x5000, 0x1200), (0x6000, 0x1300)],
            read,
        );
        assert_eq!(
            found.cold_parts.into_iter().collect::<Vec<_>>(),
            vec![(0x4000, 0x4030)]
        );
        assert!(found.fragments.is_empty());
        assert_eq!(
            found.lsda.into_iter().collect::<Vec<_>>(),
            vec![(0x4000, (0x4030, 0x9000)), (0x5000, (0x5040, 0x9100))]
        );
        assert_eq!(
            found.without_handlers.into_iter().collect::<Vec<_>>(),
            vec![0x6000]
        );
    }

    /// An LSDA pointer encoded indirect (0x80) holds the address of a word
    /// that holds the table's address, which this reader does not follow:
    /// the row has handlers, at an address not known.
    #[test]
    fn an_indirect_lsda_pointer_gives_no_table_address() {
        let mut indirect = cold_cie(&[0x0e, 8, 0x0c, 7, 8, 0]);
        // The LSDA encoding byte follows "zLR\0", the alignments, the
        // return column and the augmentation length.
        assert_eq!(indirect[17], 0x1b);
        indirect[17] = 0x9b;
        let direct = cold_cie(&[0x0e, 8, 0x0c, 7, 8, 0]);
        let first = fde_with_lsda(0x1100, 0x1000, 0x4000, 0x30, 0x9000);
        let second = fde_with_lsda(0x1200, 0x1080, 0x5000, 0x30, 0x9100);
        let read = |address: u64, _limit: usize| -> Option<Vec<u8>> {
            match address {
                0x1000 => Some(indirect.clone()),
                0x1080 => Some(direct.clone()),
                0x1100 => Some(first.clone()),
                0x1200 => Some(second.clone()),
                _ => None,
            }
        };
        let found = facts(&[(0x4000, 0x1100), (0x5000, 0x1200)], read);
        assert_eq!(
            found.lsda.into_iter().collect::<Vec<_>>(),
            vec![(0x5000, (0x5030, 0x9100))]
        );
        assert!(found.without_handlers.is_empty());
    }

    /// The stack-argument bytes a row states at a call: what the unwinder
    /// adds to the stack pointer the call leaves before entering a landing
    /// pad. Clang states them around calls whose arguments it pushes.
    #[test]
    fn args_size_is_read_at_each_call_of_a_row_with_handlers() {
        let plain = cold_cie(&[0x0e, 8, 0x0c, 7, 8, 0]);
        // push rbx; sub rsp,0x10 (rbx saved); args_size 0 at +8; 16 from
        // +0x1d, before two pushes and the call at +0x3e; 0 again from +0x4a.
        let pushed = fde_with_program(
            0x1100,
            0x1000,
            0x5000,
            0x80,
            0x9000,
            &[
                0x41, 0x0e, 16, 0x44, 0x0e, 32, 0x83, 2, 0x43, 0x2e, 0, 0x55, 0x2e, 16, 0x5f, 0x0e,
                40, 0x42, 0x0e, 48, 0x49, 0x0e, 32, 0x43, 0x2e, 0,
            ],
        );
        // 8 from the start; remembered; 0 from +4; restored at +8, where
        // the two unwinders disagree; 24 again from +0xc.
        let restored = fde_with_program(
            0x1200,
            0x1000,
            0x6000,
            0x40,
            0x9100,
            &[0x2e, 8, 0x0a, 0x44, 0x2e, 0, 0x44, 0x0b, 0x44, 0x2e, 24],
        );
        // A remembered state restored with the same size changes nothing.
        let agreed = fde_with_program(
            0x1300,
            0x1000,
            0x7000,
            0x40,
            0x9200,
            &[0x0a, 0x44, 0x0e, 16, 0x44, 0x0b],
        );
        // An instruction the reader does not step over (DW_CFA_set_loc).
        let unread = fde_with_program(
            0x1400,
            0x1000,
            0x8000,
            0x40,
            0x9300,
            &[0x44, 0x01, 0, 0, 0, 0],
        );
        // Longer than one read of an entry's head: the rest is read too.
        let mut long_program = vec![0u8; 300];
        long_program.extend([0x2e, 32]);
        let long = fde_with_program(0x1500, 0x1000, 0xa000, 0x40, 0x9400, &long_program);
        let read = |address: u64, limit: usize| -> Option<Vec<u8>> {
            let bytes = match address {
                0x1000 => plain.clone(),
                0x1100 => pushed.clone(),
                0x1200 => restored.clone(),
                0x1300 => agreed.clone(),
                0x1400 => unread.clone(),
                0x1500 => long.clone(),
                _ => return None,
            };
            Some(bytes[..bytes.len().min(limit)].to_vec())
        };
        let found = facts(
            &[
                (0x5000, 0x1100),
                (0x6000, 0x1200),
                (0x7000, 0x1300),
                (0x8000, 0x1400),
                (0xa000, 0x1500),
            ],
            read,
        );
        assert_eq!(
            found.args_size.get(&0x5000),
            Some(&vec![
                (0x5000, Some(0)),
                (0x501d, Some(16)),
                (0x504a, Some(0))
            ])
        );
        assert_eq!(found.args_size_at(0x5014, 5), Some(0));
        assert_eq!(found.args_size_at(0x503e, 5), Some(16));
        assert_eq!(found.args_size_at(0x501d, 5), Some(16));
        assert_eq!(found.args_size_at(0x504f, 5), Some(0));
        // A change inside the call instruction.
        assert_eq!(found.args_size_at(0x501b, 5), None);
        assert_eq!(
            found.args_size.get(&0x6000),
            Some(&vec![
                (0x6000, Some(8)),
                (0x6004, Some(0)),
                (0x6008, None),
                (0x600c, Some(24))
            ])
        );
        assert_eq!(found.args_size_at(0x6000, 2), Some(8));
        assert_eq!(found.args_size_at(0x6008, 2), None);
        assert_eq!(found.args_size_at(0x600c, 2), Some(24));
        assert!(!found.args_size.contains_key(&0x7000));
        assert_eq!(found.args_size_at(0x7010, 5), Some(0));
        assert_eq!(found.args_size_at(0x8000, 2), Some(0));
        assert_eq!(found.args_size_at(0x8004, 2), None);
        assert_eq!(found.args_size_at(0xa000, 2), Some(32));
        // No row covers it.
        assert_eq!(found.args_size_at(0x9000, 5), None);
    }

    /// An `.eh_frame` at `at` with an entry for each of `entries`: a CIE
    /// (none), or the FDE of a range under the CIE at an index. Closed by the
    /// terminator.
    fn table(at: u64, entries: &[Option<(usize, u64, u32)>]) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut starts = Vec::new();
        for entry in entries {
            let here = at + bytes.len() as u64;
            starts.push(here);
            bytes.extend(match *entry {
                None => cie(),
                Some((under, begin, range)) => fde(here, starts[under], begin, range, &[]),
            });
        }
        bytes.extend([0; 4]);
        bytes
    }

    #[test]
    fn only_the_next_entry_can_be_the_cold_part_of_a_function() {
        // f, its part (whose first rules may be a function's), then g; an
        // empty function at the part's start, h's code, and code with no
        // entry at 0x9000.
        let (f, part, g, h) = (0x5000, 0x1000, 0x5100, 0x5200);
        let bytes = table(
            0x2000,
            &[
                None,
                Some((0, h, 0x20)),
                Some((0, part, 0)),
                Some((0, f, 0x40)),
                Some((0, part, 0x10)),
                Some((0, g, 0x40)),
            ],
        );
        let order = UnwindOrder::read(&bytes, 0x2000).expect("order");
        let enters = |_, _| true;
        let never = |_, _| false;
        // Forward the part may be entered whatever its function's code is;
        // back into the function only where that code enters the part.
        assert!(!order.apart(f + 0x3b, part, never));
        assert!(!order.apart(part + 8, f, enters));
        assert!(order.apart(part + 8, f, |first, second| {
            assert_eq!((first, second), ((f, f + 0x40), (part, part + 0x10)));
            false
        }));
        assert!(!order.apart(f, f + 0x10, never));
        // Past another entry, or to code without one.
        assert!(order.apart(f + 0x3b, g, enters));
        assert!(order.apart(g + 4, f, enters));
        assert!(order.apart(g + 4, 0x9000, enters));
        // A jump from code without an entry says nothing.
        assert!(!order.apart(0x9000, g, never));
        // h is next to the empty function at the part's start.
        assert!(!order.apart(h, part, never));
    }

    #[test]
    fn an_unwind_table_not_in_the_compilers_order_proves_nothing() {
        let read = |entries: &[_]| UnwindOrder::read(&table(0x2000, entries), 0x2000);
        let row = |cie: usize, at: u64| Some((cie, 0x5000 + at * 0x100, 0x40));
        // GNU ld points an entry back to an equal CIE of an earlier object.
        assert!(read(&[None, row(0, 0), None, row(2, 1), row(0, 2)]).is_some());
        // Each CIE's entries together (gold, lld), or the CIEs first (mold).
        assert!(read(&[None, row(0, 0), row(0, 2), None, row(3, 1)]).is_none());
        assert!(read(&[None, None, row(0, 0), row(1, 1), row(0, 2)]).is_none());
        // Two entries for the same code.
        assert!(read(&[None, row(0, 0), row(0, 0)]).is_none());
        // Entries behind the terminator, or cut off.
        let mut bytes = table(0x2000, &[None, row(0, 0)]);
        assert!(UnwindOrder::read(&bytes, 0x2000).is_some());
        assert!(UnwindOrder::read(&bytes[..bytes.len() - 6], 0x2000).is_none());
        bytes.extend(fde(0x2000 + bytes.len() as u64, 0x2000, 0x6000, 0x40, &[]));
        assert!(UnwindOrder::read(&bytes, 0x2000).is_none());
    }
}
