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
    /// Every row read, with the exclusive end of its range.
    pub ranges: BTreeMap<u64, u64>,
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
            found.ranges.insert(start, end);
        }
        if let Some(lsda) = entry.lsda_address
            && entry.range > 0
        {
            found.lsda.insert(start, (end, lsda));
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
        }
    }
    found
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
    Some(Cie {
        pointer_encoding,
        lsda_encoding,
        has_length,
        standard_entry,
        mid_frame,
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
                .and_then(|value| match lsda_encoding & 0x70 {
                    0x00 => Some(value as u64),
                    0x10 => field.checked_add_signed(value),
                    _ => None,
                });
        }
        cursor.at = data_end;
    } else if cie.lsda_encoding.is_some() {
        return None;
    }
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
    })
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
}
