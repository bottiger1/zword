//! The stores the x86-64 unwind tables of an image call register saves.
//!
//! A compiler describes each register its prologue saves, so that the
//! unwinder can put the caller's value back: `UNWIND_INFO` codes in a PE
//! (Microsoft, "x64 exception handling"), `DW_CFA_offset` in the frame
//! descriptions of an ELF (`crate::unwind_fragments`). A store the program
//! itself makes of a register's value (a global register variable or an
//! argument kept in an array) has no such entry, whatever the code around
//! it looks like.
//!
//! An entry holds from an address on, by which its store is done. Compilers
//! may give one after several stores (MSVC gives the whole prologue's end
//! for a save in a home slot), so the entry names the store only together
//! with the slot and the register, for a caller that knows no other store
//! writes the slot.

/// One saved register.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RegisterSave {
    pub register: String,
    /// The slot, from the entry stack pointer.
    pub offset: i64,
    /// The store lies below this address.
    pub done: u64,
}

const PE_REGISTERS: [&str; 16] = [
    "rax", "rcx", "rdx", "rbx", "rsp", "rbp", "rsi", "rdi", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];
const DWARF_REGISTERS: [&str; 16] = [
    "rax", "rdx", "rcx", "rbx", "rsi", "rdi", "rbp", "rsp", "r8", "r9", "r10", "r11", "r12", "r13",
    "r14", "r15",
];

/// The name of the x86-64 register with this DWARF number.
pub(crate) fn dwarf_register(number: u64) -> Option<String> {
    match usize::try_from(number).ok()? {
        number @ 0..=15 => Some(DWARF_REGISTERS[number].to_owned()),
        number @ 17..=32 => Some(format!("xmm{}", number - 17)),
        _ => None,
    }
}

/// The `.pdata` row that covers the RVA `at`: its begin and end and the
/// RVA of its unwind record. `row(i)` is the row at index `i` of `count`,
/// which the loader requires to be in ascending order.
pub(crate) fn pe_row(
    at: u64,
    count: u64,
    row: impl Fn(u64) -> Option<(u64, u64, u64)>,
) -> Option<(u64, u64, u64)> {
    let (mut low, mut high) = (0, count);
    while low < high {
        let middle = low + (high - low) / 2;
        let found = row(middle)?;
        if at < found.0 {
            high = middle;
        } else if at >= found.1 {
            low = middle + 1;
        } else {
            return Some(found);
        }
    }
    None
}

/// What one `UNWIND_INFO` says, its operations in the order they ran.
struct Record {
    operations: Vec<(u64, Operation)>,
    /// The row this one continues: its begin and unwind record.
    parent: Option<(u64, u64)>,
}

enum Operation {
    Push(usize),
    Allocate(i64),
    SetFrame,
    /// A save this many bytes above the frame's base.
    Save(String, i64),
}

fn pe_record(unwind: u64, read: &impl Fn(u64, usize) -> Option<Vec<u8>>) -> Option<Record> {
    let word =
        |bytes: &[u8], at: usize| Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let header = read(unwind, 4)?;
    let (version, flags) = (header.first()? & 7, header.first()? >> 3);
    let count = usize::from(*header.get(2)?);
    if !matches!(version, 1 | 2) {
        return None;
    }
    let codes = if count == 0 {
        Vec::new()
    } else {
        read(unwind + 4, 2 * count)?
    };
    if codes.len() != 2 * count {
        return None;
    }
    let mut operations = Vec::new();
    let mut at = 0;
    while at < count {
        let code = &codes[2 * at..];
        let (kind, info) = (code[1] & 15, usize::from(code[1] >> 4));
        let short = || {
            Some(i64::from(u16::from_le_bytes(
                code.get(2..4)?.try_into().ok()?,
            )))
        };
        let long = || Some(i64::from(word(code, 2)?));
        let (slots, operation) = match (kind, info) {
            (0, _) => (1, Some(Operation::Push(info))),
            (1, 0) => (2, Some(Operation::Allocate(short()? * 8))),
            (1, 1) => (3, Some(Operation::Allocate(long()?))),
            (2, _) => (1, Some(Operation::Allocate(info as i64 * 8 + 8))),
            (3, _) => (1, Some(Operation::SetFrame)),
            (4, _) => (
                2,
                Some(Operation::Save(PE_REGISTERS[info].to_owned(), short()? * 8)),
            ),
            (5, _) => (
                3,
                Some(Operation::Save(PE_REGISTERS[info].to_owned(), long()?)),
            ),
            // Where version 2 says the epilogues are.
            (6, _) if version == 2 => (1, None),
            (8, _) => (
                2,
                Some(Operation::Save(format!("xmm{info}"), short()? * 16)),
            ),
            (9, _) => (3, Some(Operation::Save(format!("xmm{info}"), long()?))),
            // A machine frame, or an operation of no known meaning.
            _ => return None,
        };
        operations.extend(operation.map(|operation| (u64::from(code[0]), operation)));
        at += slots;
    }
    operations.reverse();
    let parent = if flags & 4 != 0 {
        let row = read(unwind + 4 + 2 * (count as u64).next_multiple_of(2), 12)?;
        Some((u64::from(word(&row, 0)?), u64::from(word(&row, 8)?)))
    } else {
        None
    };
    Some(Record { operations, parent })
}

/// The saves the code of a `.pdata` row makes, from the unwind record of
/// the row and those it continues, whose code ran before. All addresses are
/// RVAs. `None` for records that are damaged or say something not read here.
pub(crate) fn pe_saves(
    begin: u64,
    unwind: u64,
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Vec<RegisterSave>> {
    const MAX_CHAIN: usize = 32;
    let mut records = Vec::new();
    let mut next = Some((begin, unwind));
    while let Some((begin, unwind)) = next {
        if records.len() == MAX_CHAIN {
            return None;
        }
        // An odd RVA names the row this one continues.
        if unwind & 1 != 0 {
            let row = read(unwind & !1, 12)?;
            let word = |at: usize| {
                Some(u64::from(u32::from_le_bytes(
                    row.get(at..at + 4)?.try_into().ok()?,
                )))
            };
            next = Some((word(0)?, word(8)?));
            records.push((
                begin,
                Record {
                    operations: Vec::new(),
                    parent: next,
                },
            ));
            continue;
        }
        let record = pe_record(unwind, &read)?;
        next = record.parent;
        records.push((begin, record));
    }
    let mut saves = Vec::new();
    // Bytes below the entry stack pointer, and where the frame register was
    // set, which the saves are counted from when there is one.
    let mut depth = 0_i64;
    let mut frame = None;
    for (begin, record) in records.iter().rev() {
        saves.clear();
        let mut stored = Vec::new();
        for (after, operation) in &record.operations {
            let done = begin.checked_add(*after)?;
            match operation {
                Operation::Push(register) => {
                    depth = depth.checked_add(8)?;
                    saves.push(RegisterSave {
                        register: PE_REGISTERS[*register].to_owned(),
                        offset: -depth,
                        done,
                    });
                }
                Operation::Allocate(bytes) => depth = depth.checked_add(*bytes)?,
                Operation::SetFrame => frame = Some(depth),
                Operation::Save(register, above) => stored.push((register, *above, done)),
            }
        }
        for (register, above, done) in stored {
            saves.push(RegisterSave {
                register: register.clone(),
                offset: above.checked_sub(frame.unwrap_or(depth))?,
                done,
            });
        }
    }
    Some(saves)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn save(register: &str, offset: i64, done: u64) -> RegisterSave {
        RegisterSave {
            register: register.to_owned(),
            offset,
            done,
        }
    }

    /// A reader of `records`, each at its RVA.
    fn reader<const N: usize>(
        records: [(u64, Vec<u8>); N],
    ) -> impl Fn(u64, usize) -> Option<Vec<u8>> {
        move |at, length| {
            records.iter().find_map(|(start, bytes)| {
                let from = usize::try_from(at.checked_sub(*start)?).ok()?;
                Some(bytes.get(from..from + length)?.to_vec())
            })
        }
    }

    /// `mov [rsp+8],rbx; push rdi; sub rsp,20h` with the codes MSVC emits:
    /// the save in the home slot is given at the end of the prologue.
    #[test]
    fn a_home_slot_and_a_push_are_counted_from_the_entry() {
        let codes = vec![1, 10, 4, 0, 10, 0x34, 6, 0, 10, 0x32, 6, 0x70];
        assert_eq!(
            pe_saves(0x1000, 0x5000, reader([(0x5000, codes)])),
            Some(vec![save("rdi", -8, 0x1006), save("rbx", 8, 0x100a)])
        );
    }

    /// `push rbp; sub rsp,50h; lea rbp,[rsp+20h]; movaps [rbp+10h],xmm6`,
    /// its save counted from the frame's base, 0x30 above it; and a row
    /// that continues it and saves RSI at `[rsp+58h]`.
    #[test]
    fn a_frame_register_and_a_chained_row() {
        let codes = vec![
            1, 14, 5, 0x25, 14, 0x68, 3, 0, 10, 0x03, 5, 0x92, 1, 0x50, 0, 0,
        ];
        let mut chained = vec![0x21, 5, 2, 0, 5, 0x64, 11, 0];
        for word in [0x1000_u32, 0x1040, 0x5000] {
            chained.extend(word.to_le_bytes());
        }
        let read = reader([(0x5000, codes), (0x5100, chained)]);
        assert_eq!(
            pe_saves(0x1000, 0x5000, &read),
            Some(vec![save("rbp", -8, 0x1001), save("xmm6", -0x28, 0x100e)])
        );
        assert_eq!(
            pe_saves(0x1040, 0x5100, &read),
            Some(vec![save("rsi", 0, 0x1045)])
        );
    }

    #[test]
    fn a_damaged_record_names_no_save() {
        // Cut codes, an operation of no meaning, a chain onto itself.
        let cut = reader([(0x5000, vec![1, 4, 4, 0, 4, 0x34])]);
        assert_eq!(pe_saves(0x1000, 0x5000, cut), None);
        let unknown = reader([(0x5000, vec![1, 4, 1, 0, 4, 0x37])]);
        assert_eq!(pe_saves(0x1000, 0x5000, unknown), None);
        let mut looped = vec![0x21, 0, 0, 0];
        for word in [0x1000_u32, 0x1040, 0x5000] {
            looped.extend(word.to_le_bytes());
        }
        assert_eq!(pe_saves(0x1000, 0x5000, reader([(0x5000, looped)])), None);
    }

    #[test]
    fn a_row_is_found_by_an_address_inside_it() {
        let rows = [(0x10, 0x20, 1), (0x20, 0x28, 2), (0x40, 0x50, 3)];
        let row = |at| pe_row(at, 3, |index| rows.get(index as usize).copied());
        assert_eq!(row(0x1f), Some(rows[0]));
        assert_eq!(row(0x20), Some(rows[1]));
        assert_eq!(row(0x28), None);
        assert_eq!(row(0x4f), Some(rows[2]));
        assert_eq!(row(0x50), None);
    }
}
