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
/// is truncated, uses an encoding this reader does not take, or has more
/// than [`MAX_ROWS`] rows.
pub(crate) fn parse(
    bytes: &[u8],
    address: u64,
    function: u64,
    next: Option<u64>,
) -> Option<CallSiteTable> {
    let mut cursor = Cursor { bytes, at: 0 };
    let lp_encoding = cursor.u8()?;
    let lp_start = if lp_encoding == OMIT {
        function
    } else {
        let field = address.checked_add(cursor.at as u64)?;
        let value = cursor.value(lp_encoding)?;
        match lp_encoding & 0x70 {
            0x00 => value,
            0x10 => field.wrapping_add(value),
            _ => return None,
        }
    };
    let type_encoding = cursor.u8()?;
    if type_encoding != OMIT {
        // The type table's offset; the types are not read here.
        cursor.uleb()?;
    }
    let site_encoding = cursor.u8()?;
    // Call-site fields are offsets: only the plain formats are used.
    if site_encoding & 0x70 != 0 || !matches!(site_encoding & 0x0f, 0x01 | 0x03 | 0x04 | 0x0b) {
        return None;
    }
    let length = usize::try_from(cursor.uleb()?).ok()?;
    let mut end = cursor.at.checked_add(length)?;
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
        table.rows.push(CallSite {
            start,
            end: start.checked_add(size)?,
            landing_pad: (pad != 0).then(|| lp_start.wrapping_add(pad)),
            action,
        });
        table.row_bytes.push((row_start, cursor.at - row_start));
    }
    table.address = address;
    Some(table)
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
