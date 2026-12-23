//! The call-site table of a language-specific data area (LSDA), the
//! `.gcc_except_table` record an x86-64 ELF frame description entry (FDE)
//! points at: which ranges of a function's calls are protected and where
//! the landing pad of each range starts.
//!
//! Layout (Itanium C++ ABI "Exception Handling", LSB "Exception Frames"):
//!
//! ```text
//! u8      LPStart encoding (DW_EH_PE_omit: landing pads are relative to
//!         the start of the FDE's range)
//! ptr     LPStart, when not omitted
//! u8      TType encoding
//! uleb128 TType base offset, when TType is not omitted
//! u8      call-site encoding (uleb128 for GCC, udata4 for Clang)
//! uleb128 call-site table length
//! rows    start, length, landing pad (all in the call-site encoding,
//!         relative to the FDE's range start and LPStart) and a uleb128
//!         action (0: cleanup only, else 1 + offset into the action table)
//! ```
//!
//! A function split into parts, each with an FDE of its own, has one such
//! table per part, laid out one after the other with the first table's
//! call-site length running over the tables of the later parts (as one
//! compiler writes them). The caller passes where the next table starts,
//! and a table's rows end there (after at most three bytes of zero
//! alignment).
//!
//! This reads the bytes as they are; anything it does not understand makes
//! the whole table unreadable rather than partly read.

/// Rows read from one table.
pub(crate) const MAX_ROWS: usize = 4096;

const OMIT: u8 = 0xff;

/// One row of a call-site table, with addresses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CallSite {
    pub start: u64,
    pub end: u64,
    /// `None`: an exception thrown by a call in the range is not caught here.
    pub landing_pad: Option<u64>,
    /// 0 for a cleanup, otherwise 1 + the offset of the first action record.
    pub action: u64,
}

/// The call-site table of one function.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct CallSiteTable {
    pub rows: Vec<CallSite>,
    /// Where each row's bytes are, as (offset from the table's start,
    /// length), in the order of `rows`.
    pub row_bytes: Vec<(usize, usize)>,
    /// The table's virtual address and file offset, when the caller
    /// records them.
    pub address: u64,
    pub file_offset: u64,
    /// Where the action table starts: right after the call-site table as
    /// its header states its length.
    pub action_table: u64,
    /// The type table's encoding and base (the end of the table, which
    /// entries are indexed backwards from), when the header states one.
    pub types: Option<(u8, u64)>,
}

impl CallSiteTable {
    /// The distinct landing pads, ascending, each with whether every row
    /// that lands there is a cleanup (action 0).
    pub fn landing_pads(&self) -> Vec<(u64, bool)> {
        let mut pads: std::collections::BTreeMap<u64, bool> = Default::default();
        for row in &self.rows {
            if let Some(pad) = row.landing_pad {
                *pads.entry(pad).or_insert(true) &= row.action == 0;
            }
        }
        pads.into_iter().collect()
    }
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

    fn fixed<const N: usize>(&mut self) -> Option<[u8; N]> {
        let end = self.at.checked_add(N)?;
        let raw = self.bytes.get(self.at..end)?.try_into().ok()?;
        self.at = end;
        Some(raw)
    }

    /// A value in the format (low nibble) of a DW_EH_PE encoding, before
    /// any application (`pcrel` and the like): unsigned as two's complement.
    fn value(&mut self, encoding: u8) -> Option<u64> {
        Some(match encoding & 0x0f {
            0x00 | 0x04 => u64::from_le_bytes(self.fixed()?),
            0x01 => self.uleb()?,
            0x02 => u64::from(u16::from_le_bytes(self.fixed()?)),
            0x03 => u64::from(u32::from_le_bytes(self.fixed()?)),
            0x09 => self.sleb()? as u64,
            0x0a => i16::from_le_bytes(self.fixed()?) as u64,
            0x0b => i32::from_le_bytes(self.fixed()?) as u64,
            0x0c => i64::from_le_bytes(self.fixed()?) as u64,
            _ => return None,
        })
    }
}

/// Parse the LSDA in `bytes`, which start at virtual address `address`, of
/// the function whose FDE range starts at `function`. `next` is the address
/// of the next table another FDE points at, if any. `None` when the table
/// is truncated, uses an encoding this reader does not take (an indirect
/// LPStart or call-site field among them), has more than [`MAX_ROWS`]
/// rows, or has a row that starts before the previous one ends: the
/// personality routine takes the first row that covers an address and
/// stops at the first that starts past it, so it would not use such rows
/// as listed.
pub(crate) fn parse(
    bytes: &[u8],
    address: u64,
    function: u64,
    next: Option<u64>,
) -> Option<CallSiteTable> {
    parse_shared(bytes, address, next)?.of(function, None)
}

/// A call-site table read once for every function whose FDE names it: its
/// rows are offsets from the start of the function's range, as are its
/// landing pads when LPStart is omitted.
#[derive(Debug, Clone)]
pub(crate) struct SharedTable {
    /// The table read for a function at address 0.
    table: CallSiteTable,
    /// The landing pads are offsets from the function's start.
    pads_relative: bool,
}

impl SharedTable {
    /// The table of the function whose FDE range is `function..end`: with
    /// `end`, only the rows over code of that range (a row of no length
    /// when it lies there), the rows the unwinder can find for an address
    /// it covers, found by a binary search of the rows, which ascend.
    /// `None` when an address of the table does not fit (as [`parse`]).
    pub(crate) fn of(&self, function: u64, end: Option<u64>) -> Option<CallSiteTable> {
        if let Some(last) = self.table.rows.last() {
            function.checked_add(last.end)?;
        }
        let kept = match end {
            Some(end) => {
                let length = end.saturating_sub(function);
                self.table.rows.partition_point(|row| row.start < length)
            }
            None => self.table.rows.len(),
        };
        let rows = self.table.rows[..kept]
            .iter()
            .map(|row| CallSite {
                start: function + row.start,
                end: function + row.end,
                landing_pad: row.landing_pad.map(|pad| {
                    if self.pads_relative {
                        function.wrapping_add(pad)
                    } else {
                        pad
                    }
                }),
                action: row.action,
            })
            .collect();
        Some(CallSiteTable {
            rows,
            row_bytes: self.table.row_bytes[..kept].to_vec(),
            ..self.table.clone_header()
        })
    }
}

impl CallSiteTable {
    /// The table without its rows.
    fn clone_header(&self) -> CallSiteTable {
        CallSiteTable {
            rows: Vec::new(),
            row_bytes: Vec::new(),
            address: self.address,
            file_offset: self.file_offset,
            action_table: self.action_table,
            types: self.types,
        }
    }
}

/// Parse the LSDA in `bytes`, which start at virtual address `address`,
/// once for every function that names it ([`SharedTable::of`]); `next` and
/// what makes it `None` as for [`parse`].
pub(crate) fn parse_shared(bytes: &[u8], address: u64, next: Option<u64>) -> Option<SharedTable> {
    let function = 0u64;
    let mut cursor = Cursor { bytes, at: 0 };
    let lp_encoding = cursor.u8()?;
    let pads_relative = lp_encoding == OMIT;
    let lp_start = if lp_encoding == OMIT {
        function
    } else {
        let field = address.checked_add(cursor.at as u64)?;
        let value = cursor.value(lp_encoding)?;
        match lp_encoding & 0xf0 {
            0x00 => value,
            0x10 => field.wrapping_add(value),
            _ => return None,
        }
    };
    let type_encoding = cursor.u8()?;
    let types = if type_encoding == OMIT {
        None
    } else {
        // The type table's base is relative to the end of this field.
        let offset = cursor.uleb()?;
        let base = address.checked_add(cursor.at as u64)?.checked_add(offset)?;
        Some((type_encoding, base))
    };
    let site_encoding = cursor.u8()?;
    // Call-site fields are offsets: only the plain formats are used.
    if site_encoding & 0xf0 != 0 || !matches!(site_encoding & 0x0f, 0x01 | 0x03 | 0x04 | 0x0b) {
        return None;
    }
    let length = usize::try_from(cursor.uleb()?).ok()?;
    let mut end = cursor.at.checked_add(length)?;
    let action_table = address.checked_add(end as u64)?;
    // A table that runs over the next one ends where it starts, after
    // fewer than a row's bytes of zero alignment.
    let mut aligned = false;
    if let Some(next) = next
        .and_then(|next| next.checked_sub(address))
        .and_then(|next| usize::try_from(next).ok())
        && next > cursor.at
        && next < end
    {
        end = next;
        aligned = true;
    }
    if end > bytes.len() {
        return None;
    }
    let mut table = CallSiteTable::default();
    while cursor.at < end {
        if aligned && end - cursor.at < 4 && bytes[cursor.at..end].iter().all(|&byte| byte == 0) {
            break;
        }
        if table.rows.len() >= MAX_ROWS {
            return None;
        }
        let row_start = cursor.at;
        let start = cursor.value(site_encoding)?;
        let size = cursor.value(site_encoding)?;
        let pad = cursor.value(site_encoding)?;
        let action = cursor.uleb()?;
        if cursor.at > end {
            return None;
        }
        let start = function.checked_add(start)?;
        if table.rows.last().is_some_and(|last| start < last.end) {
            return None;
        }
        table.rows.push(CallSite {
            start,
            end: start.checked_add(size)?,
            landing_pad: (pad != 0).then(|| lp_start.wrapping_add(pad)),
            action,
        });
        table.row_bytes.push((row_start, cursor.at - row_start));
    }
    table.address = address;
    table.action_table = action_table;
    table.types = types;
    Some(SharedTable {
        table,
        pads_relative,
    })
}

/// Action records followed for one call-site row, at most.
pub(crate) const MAX_CLAUSES: usize = 16;
/// Bytes of a caught type's name kept, at most.
pub(crate) const MAX_TYPE_NAME_BYTES: usize = 256;

/// One entry of a row's action chain, in the order the personality routine
/// tries them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Clause {
    /// A catch whose type table entry `filter` (counted from 1 backwards
    /// from the base) holds a type_info reference. The landing pad receives
    /// `filter` as its selector when the exception matches.
    Catch { filter: i64, entry: Option<Entry> },
    /// Filter 0: the landing pad runs cleanups and unwinding continues.
    Cleanup,
    /// A negative filter: an exception specification.
    Specification { filter: i64 },
}

/// What a type table entry holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A null entry: the clause catches every exception (`catch (...)`).
    Any,
    /// The address of a type_info object.
    TypeInfo(u64),
    /// The address of a pointer slot that holds a type_info's address
    /// (`DW_EH_PE_indirect`): the loader fills it.
    Slot(u64),
}

/// The action chain that starts at the one-based action `action` of
/// `table`, with each catch's type table entry decoded. `read(address,
/// length)` returns up to `length` mapped bytes at `address`. `None` when a
/// record or entry cannot be read, uses an encoding this reader does not
/// take, or the chain is longer than [`MAX_CLAUSES`].
pub(crate) fn clauses(
    table: &CallSiteTable,
    action: u64,
    read: &dyn Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Vec<Clause>> {
    let mut at = table.action_table.checked_add(action.checked_sub(1)?)?;
    let mut chain = Vec::new();
    loop {
        if chain.len() == MAX_CLAUSES {
            return None;
        }
        let bytes = read(at, 20)?;
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        let filter = cursor.sleb()?;
        let field = cursor.at;
        let next = cursor.sleb()?;
        chain.push(match filter {
            0 => Clause::Cleanup,
            filter if filter < 0 => Clause::Specification { filter },
            filter => Clause::Catch {
                filter,
                entry: table
                    .types
                    .and_then(|(encoding, base)| entry(encoding, base, filter, read)),
            },
        });
        if next == 0 {
            return Some(chain);
        }
        // The displacement counts from the start of its own field.
        at = at.checked_add(field as u64)?.checked_add_signed(next)?;
    }
}

/// The types the exception specification `filter` (negative) of `table`
/// lists: the runtime takes the exception where none of them matches it.
/// `None` as for [`clauses`], and when the list is longer than
/// [`MAX_ROWS`].
pub(crate) fn specification(
    table: &CallSiteTable,
    filter: i64,
    read: &dyn Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Vec<Entry>> {
    let (encoding, base) = table.types?;
    // The lists lie behind the type table, as uleb128 filters up to a zero.
    let mut at = base.checked_add(filter.checked_neg()?.checked_sub(1)?.try_into().ok()?)?;
    let mut listed = Vec::new();
    while listed.len() <= MAX_ROWS {
        let bytes = read(at, 10)?;
        let mut cursor = Cursor {
            bytes: &bytes,
            at: 0,
        };
        let filter = cursor.uleb()?;
        if filter == 0 {
            return Some(listed);
        }
        listed.push(entry(encoding, base, filter.try_into().ok()?, read)?);
        at = at.checked_add(cursor.at as u64)?;
    }
    None
}

/// The type table entry `filter` below `base`.
fn entry(
    encoding: u8,
    base: u64,
    filter: i64,
    read: &dyn Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Entry> {
    let size: u64 = match encoding & 0x0f {
        0x00 | 0x04 | 0x0c => 8,
        0x02 | 0x0a => 2,
        0x03 | 0x0b => 4,
        _ => return None,
    };
    let at = base.checked_sub(size.checked_mul(u64::try_from(filter).ok()?)?)?;
    let bytes = read(at, size as usize)?;
    let value = Cursor {
        bytes: &bytes,
        at: 0,
    }
    .value(encoding)?;
    // A null entry stays null whatever the application (as the
    // personality routine reads it).
    if value == 0 {
        return Some(Entry::Any);
    }
    let address = match encoding & 0x70 {
        0x00 => value,
        0x10 => at.wrapping_add(value),
        _ => return None,
    };
    Some(if encoding & 0x80 != 0 {
        Entry::Slot(address)
    } else {
        Entry::TypeInfo(address)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A GCC table: LPStart and TType omitted, uleb128 call sites.
    #[test]
    fn a_gcc_table_without_types_is_read() {
        let bytes = [
            0xff, 0xff, 0x01, 0x08, // header, 8 bytes of rows
            0x05, 0x04, 0x20, 0x00, // 0x1005..0x1009 -> pad 0x1020, cleanup
            0x10, 0x03, 0x00, 0x00, // 0x1010..0x1013, no pad
        ];
        let table = parse(&bytes, 0x9000, 0x1000, None).unwrap();
        assert_eq!(
            table.rows,
            [
                CallSite {
                    start: 0x1005,
                    end: 0x1009,
                    landing_pad: Some(0x1020),
                    action: 0,
                },
                CallSite {
                    start: 0x1010,
                    end: 0x1013,
                    landing_pad: None,
                    action: 0,
                },
            ]
        );
        assert_eq!(table.landing_pads(), [(0x1020, true)]);
    }

    /// `throw(B, A)` and `throw()`, behind the types A and B.
    #[test]
    fn an_exception_specification_lists_its_types() {
        let start = 0x7f8;
        let memory = [
            0x00, 0x60, 0x00, 0x00, // type 2: B, at 0x6000
            0x00, 0x50, 0x00, 0x00, // type 1: A, at 0x5000
            0x02, 0x01, 0x00, // filter -1
            0x00, // filter -4
            0x03, // filter -5: a list that does not end
        ];
        let read = |address: u64, length: usize| -> Option<Vec<u8>> {
            let from = usize::try_from(address.checked_sub(start)?).ok()?;
            let bytes = memory.get(from..)?;
            (!bytes.is_empty()).then(|| bytes[..length.min(bytes.len())].to_vec())
        };
        let table = CallSiteTable {
            rows: Vec::new(),
            row_bytes: Vec::new(),
            address: 0,
            file_offset: 0,
            action_table: 0,
            types: Some((0x03, 0x800)),
        };
        assert_eq!(
            specification(&table, -1, &read),
            Some(vec![Entry::TypeInfo(0x6000), Entry::TypeInfo(0x5000)])
        );
        assert_eq!(specification(&table, -4, &read), Some(Vec::new()));
        assert_eq!(specification(&table, -5, &read), None);
        assert_eq!(specification(&table, 1, &read), None);
    }

    /// Tables the personality routine reads otherwise than as listed, or
    /// through a pointer this reader does not follow, are not read.
    #[test]
    fn unordered_rows_and_indirect_fields_are_refused() {
        let table = |lp: &[u8], site: u8, rows: &[[u8; 4]]| {
            let mut bytes = lp.to_vec();
            bytes.extend_from_slice(&[0xff, site, (rows.len() * 4) as u8]);
            for row in rows {
                bytes.extend_from_slice(row);
            }
            parse(&bytes, 0x9000, 0x1000, None)
        };
        let first = [0x10, 0x10, 0x40, 0x00]; // 0x1010..0x1020
        let after = [0x20, 0x04, 0x44, 0x00]; // 0x1020..0x1024
        assert_eq!(table(&[0xff], 0x01, &[first, after]).unwrap().rows.len(), 2);
        // A row inside the one before it, and rows out of order: the
        // runtime would use only the first row that covers an address.
        let inside = [0x18, 0x02, 0x48, 0x00];
        assert_eq!(table(&[0xff], 0x01, &[first, inside]), None);
        assert_eq!(table(&[0xff], 0x01, &[after, first]), None);
        // Call-site fields read through a pointer.
        assert_eq!(table(&[0xff], 0x81, &[first, after]), None);
        // LPStart, pc-relative, read directly and through a pointer.
        let pcrel = 0x2000u32.wrapping_sub(0x9001).to_le_bytes();
        let direct = [&[0x1b][..], &pcrel].concat();
        let rows = table(&direct, 0x01, &[first, after]).unwrap().rows;
        assert_eq!(rows[0].landing_pad, Some(0x2040));
        let indirect = [&[0x9b][..], &pcrel].concat();
        assert_eq!(table(&indirect, 0x01, &[first, after]), None);
    }

    /// A GCC table with a type table and a catch action.
    #[test]
    fn a_table_with_types_and_a_catch_is_read() {
        let bytes = [
            0xff, 0x9b, 0x0d, 0x01, 0x08, // types at +13, 8 bytes of rows
            0x04, 0x05, 0x30, 0x00, // cleanup at 0x2030
            0x10, 0x05, 0x30, 0x01, // catch at the same pad
            0x01, 0x00, // action table
            0x00, 0x00, 0x00, 0x00, // one type
        ];
        let table = parse(&bytes, 0x9000, 0x2000, None).unwrap();
        assert_eq!(table.rows.len(), 2);
        assert_eq!(table.rows[1].action, 1);
        assert_eq!(table.landing_pads(), [(0x2030, false)]);
    }

    /// The tables of a function split into two parts: the first table's
    /// length runs over the second, whose own rows are read from its FDE.
    #[test]
    fn the_rows_of_a_split_function_s_first_table_end_at_the_next() {
        // At 0x9000: LPStart pcrel 8 bytes (the part at 0x2040), a type
        // table, one row, three bytes of alignment, then the part's table
        // at 0x9014.
        let mut bytes = vec![0x10];
        bytes.extend_from_slice(&0x2040u64.wrapping_sub(0x9001).to_le_bytes());
        bytes.extend_from_slice(&[0x9b, 0x2d, 0x01, 0x20]);
        bytes.extend_from_slice(&[0x08, 0x05, 0x01, 0x03]);
        bytes.extend_from_slice(&[0x00, 0x00, 0x00]);
        assert_eq!(bytes.len(), 0x14);
        bytes.push(0x10);
        bytes.extend_from_slice(&0x2040u64.wrapping_sub(0x9015).to_le_bytes());
        bytes.extend_from_slice(&[0xff, 0x01, 0x08, 0x00, 0x0f, 0x00, 0x00]);
        bytes.extend_from_slice(&[0x0f, 0x04, 0x03, 0x00]);
        let first = parse(&bytes, 0x9000, 0x2000, Some(0x9014)).unwrap();
        assert_eq!(first.rows.len(), 1);
        assert_eq!(first.rows[0].start, 0x2008);
        assert_eq!(first.landing_pads(), [(0x2041, false)]);
        // Without the next table's address the length runs into it.
        assert_eq!(parse(&bytes, 0x9000, 0x2000, None), None);
        let part = parse(&bytes[0x14..], 0x9014, 0x2040, None).unwrap();
        assert_eq!(part.rows.len(), 2);
        assert_eq!(part.landing_pads(), [(0x2043, true)]);
    }

    /// The action chain of a row: two catches, the first of every type,
    /// read from a udata4 type table; then the same entries pc-relative
    /// and indirect, and a chain with a cleanup and a specification.
    #[test]
    fn an_action_chain_names_its_types() {
        let mut bytes = vec![0xff, 0x03, 0x12, 0x01, 0x04];
        bytes.extend_from_slice(&[0x04, 0x05, 0x30, 0x01]); // action 1
        bytes.extend_from_slice(&[0x02, 0x01, 0x01, 0x00]); // 2 -> 1
        bytes.extend_from_slice(&0u32.to_le_bytes()); // entry 2: null
        bytes.extend_from_slice(&0x5000u32.to_le_bytes()); // entry 1
        let read = |bytes: Vec<u8>| {
            move |address: u64, length: usize| {
                let at = usize::try_from(address.checked_sub(0x9000)?).ok()?;
                Some(bytes.get(at..)?.iter().take(length).copied().collect())
            }
        };
        let table = parse(&bytes, 0x9000, 0x2000, None).unwrap();
        assert_eq!(table.action_table, 0x9009);
        assert_eq!(table.types, Some((0x03, 0x9015)));
        assert_eq!(
            clauses(&table, 1, &read(bytes.clone())),
            Some(vec![
                Clause::Catch {
                    filter: 2,
                    entry: Some(Entry::Any),
                },
                Clause::Catch {
                    filter: 1,
                    entry: Some(Entry::TypeInfo(0x5000)),
                },
            ])
        );
        let mut indirect = bytes.clone();
        indirect[1] = 0x9b;
        indirect[17..21].copy_from_slice(&0x100u32.to_le_bytes());
        let table = parse(&indirect, 0x9000, 0x2000, None).unwrap();
        assert_eq!(
            clauses(&table, 3, &read(indirect.clone())),
            Some(vec![Clause::Catch {
                filter: 1,
                entry: Some(Entry::Slot(0x9011 + 0x100)),
            }])
        );
        // A cleanup then a specification (filter -1), which ends the chain.
        let mut other = bytes;
        other[9..13].copy_from_slice(&[0x00, 0x01, 0x7f, 0x00]);
        let table = parse(&other, 0x9000, 0x2000, None).unwrap();
        assert_eq!(
            clauses(&table, 1, &read(other.clone())),
            Some(vec![Clause::Cleanup, Clause::Specification { filter: -1 }])
        );
        // An action past the bytes is not read.
        assert_eq!(clauses(&table, 40, &read(other)), None);
    }

    /// A Clang table: udata4 call sites.
    #[test]
    fn a_clang_table_with_four_byte_sites_is_read() {
        let mut bytes = vec![0xff, 0xff, 0x03, 0x0d];
        for value in [0x08u32, 0x05, 0x40] {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes.push(0x00);
        let table = parse(&bytes, 0x9000, 0x3000, None).unwrap();
        assert_eq!(
            table.rows,
            [CallSite {
                start: 0x3008,
                end: 0x300d,
                landing_pad: Some(0x3040),
                action: 0,
            }]
        );
    }

    /// A table read once gives each function that names it the rows over
    /// its own range, placed at its start, with the landing pads relative
    /// to it; an absolute LPStart keeps them where it says.
    #[test]
    fn a_shared_table_gives_each_function_its_own_rows() {
        let bytes = [
            0xff, 0xff, 0x01, 0x0c, // header, 12 bytes of rows
            0x00, 0x02, 0x08, 0x00, // +0..+2 -> pad +8
            0x04, 0x02, 0x0c, 0x01, // +4..+6 -> pad +0xc, action 1
            0x40, 0x02, 0x48, 0x00, // +0x40..+0x42 -> pad +0x48
        ];
        let shared = parse_shared(&bytes, 0x9000, None).unwrap();
        let short = shared.of(0x1000, Some(0x1010)).unwrap();
        assert_eq!(
            short.rows,
            [
                CallSite {
                    start: 0x1000,
                    end: 0x1002,
                    landing_pad: Some(0x1008),
                    action: 0,
                },
                CallSite {
                    start: 0x1004,
                    end: 0x1006,
                    landing_pad: Some(0x100c),
                    action: 1,
                },
            ]
        );
        assert_eq!(short.row_bytes, [(4, 4), (8, 4)]);
        let long = shared.of(0x2000, Some(0x2080)).unwrap();
        assert_eq!(long.rows.len(), 3);
        assert_eq!(long.rows[2].landing_pad, Some(0x2048));
        assert_eq!(
            shared.of(0x3000, None).unwrap(),
            parse(&bytes, 0x9000, 0x3000, None).unwrap()
        );
        assert!(shared.of(u64::MAX - 0x10, None).is_none());
        let mut absolute = vec![0x00];
        absolute.extend_from_slice(&0x5000u64.to_le_bytes());
        absolute.extend_from_slice(&[0xff, 0x01, 0x04, 0x00, 0x02, 0x10, 0x00]);
        let shared = parse_shared(&absolute, 0x9000, None).unwrap();
        assert_eq!(
            shared.of(0x4000, Some(0x4010)).unwrap().rows[0].landing_pad,
            Some(0x5010)
        );
    }

    /// An absolute LPStart moves every landing pad.
    #[test]
    fn a_stated_landing_pad_base_is_used() {
        let mut bytes = vec![0x00];
        bytes.extend_from_slice(&0x5000u64.to_le_bytes());
        bytes.extend_from_slice(&[0xff, 0x01, 0x04, 0x00, 0x02, 0x10, 0x00]);
        let table = parse(&bytes, 0x9000, 0x4000, None).unwrap();
        assert_eq!(table.rows[0].landing_pad, Some(0x5010));
    }

    #[test]
    fn truncated_or_unknown_tables_are_refused() {
        // The rows run past the bytes.
        assert_eq!(
            parse(&[0xff, 0xff, 0x01, 0x08, 0x05, 0x04], 0, 0x1000, None),
            None
        );
        // A row ends past the stated table length.
        assert_eq!(
            parse(
                &[0xff, 0xff, 0x01, 0x03, 0x05, 0x04, 0x20, 0x00],
                0,
                0x1000,
                None
            ),
            None
        );
        // A pc-relative call-site encoding.
        assert_eq!(parse(&[0xff, 0xff, 0x1b, 0x00], 0, 0x1000, None), None);
        // An unknown LPStart application.
        assert_eq!(
            parse(&[0x30, 0, 0, 0, 0, 0xff, 0x01, 0x00], 0, 0x1000, None),
            None
        );
        assert_eq!(parse(&[], 0, 0x1000, None), None);
    }
}
