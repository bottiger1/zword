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

/// Whether the unwind record of the `.pdata` row that starts with `code`
/// describes a function entered by a call: it continues no other row, and
/// each push and allocation it tells of is an instruction of `code`, which
/// ends where the record says. A record whose frame the code does not make
/// (operations at offset 0) is one of a part entered in that frame.
pub(crate) fn pe_entered_by_call(
    unwind: u64,
    code: &[u8],
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> bool {
    use iced_x86::{Decoder, DecoderOptions, Mnemonic, OpKind, Register};
    let Some(record) = (unwind & 1 == 0)
        .then(|| pe_record(unwind, &read))
        .flatten()
        .filter(|record| record.parent.is_none())
    else {
        return false;
    };
    let last = record.operations.iter().map(|(after, _)| *after).max();
    let mut ended = std::collections::BTreeMap::new();
    let mut decoder = Decoder::with_ip(64, code, 0, DecoderOptions::NONE);
    while decoder.can_decode() && Some(decoder.ip()) < last {
        let instruction = decoder.decode();
        if instruction.is_invalid() {
            return false;
        }
        ended.insert(instruction.next_ip(), instruction);
    }
    record.operations.iter().all(|(after, operation)| {
        let instruction = ended.get(after);
        let pushed = instruction
            .filter(|found| {
                found.mnemonic() == Mnemonic::Push && found.op0_kind() == OpKind::Register
            })
            .map(|found| format!("{:?}", found.op0_register()).to_ascii_lowercase());
        match operation {
            Operation::Push(register) => pushed.as_deref() == Some(PE_REGISTERS[*register]),
            Operation::Allocate(bytes) => {
                pushed.is_some() && *bytes == 8
                    || instruction.is_some_and(|found| {
                        matches!(
                            found.mnemonic(),
                            Mnemonic::Sub | Mnemonic::Lea | Mnemonic::Add
                        ) && found.op0_kind() == OpKind::Register
                            && found.op0_register() == Register::RSP
                    })
            }
            Operation::SetFrame | Operation::Save(..) => *after > 0,
        }
    })
}

/// The unwind record of a `.pdata` row and those it continues, each with the
/// begin of its row. `None` for records that are damaged or say something not
/// read here.
fn pe_records(
    begin: u64,
    unwind: u64,
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Vec<(u64, Record)>> {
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
    Some(records)
}

/// How far below the entry stack pointer of its function the code of a
/// `.pdata` row is entered that continues another row: what the rows it
/// continues allocate and push. `None` where the row continues none, where it
/// pushes or allocates itself, where the stack pointer is counted from a
/// frame register, and for records [`pe_saves`] does not read.
pub(crate) fn pe_part_depth(
    begin: u64,
    unwind: u64,
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<i64> {
    let records = pe_records(begin, unwind, read)?;
    let (own, before) = records.split_first()?;
    let moves = |(_, operation): &(u64, Operation)| !matches!(operation, Operation::Save(..));
    if before.is_empty() || own.1.operations.iter().any(moves) {
        return None;
    }
    let mut depth = 0_i64;
    for (_, operation) in before.iter().flat_map(|(_, record)| &record.operations) {
        depth = depth.checked_add(match operation {
            Operation::Push(_) => 8,
            Operation::Allocate(bytes) => *bytes,
            Operation::SetFrame => return None,
            Operation::Save(..) => 0,
        })?;
    }
    Some(depth)
}

/// The saves the code of a `.pdata` row makes, from the unwind record of
/// the row and those it continues, whose code ran before. All addresses are
/// RVAs. `None` for records that are damaged or say something not read here.
pub(crate) fn pe_saves(
    begin: u64,
    unwind: u64,
    read: impl Fn(u64, usize) -> Option<Vec<u8>>,
) -> Option<Vec<RegisterSave>> {
    let records = pe_records(begin, unwind, read)?;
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

    /// `push rdi; sub rsp,20h`, continued by a row that saves `rsi` in a
    /// slot, which one without codes continues.
    #[test]
    fn a_part_is_entered_below_what_the_rows_before_it_allocate() {
        let first = vec![1, 6, 2, 0, 6, 0x32, 2, 0x70];
        let chained = |codes: &[u8], parent: [u32; 3]| {
            let mut record = vec![0x21, 5, codes.len() as u8 / 2, 0];
            record.extend(codes);
            record.extend(parent.iter().flat_map(|word| word.to_le_bytes()));
            record
        };
        let depth = |record: Vec<u8>, first: &[u8]| {
            let second = chained(&[5, 0x64, 11, 0], [0x1000, 0x1040, 0x5000]);
            let read = reader([(0x5000, first.to_vec()), (0x5100, second), (0x5200, record)]);
            pe_part_depth(0x1080, 0x5200, read)
        };
        let whole = [0x1000, 0x1040, 0x5000];
        assert_eq!(depth(chained(&[5, 0x64, 11, 0], whole), &first), Some(0x28));
        let second = [0x1040, 0x1080, 0x5100];
        assert_eq!(depth(chained(&[], second), &first), Some(0x28));
        // No part; one that pushes itself; a frame register.
        assert_eq!(depth(first.clone(), &first), None);
        assert_eq!(depth(chained(&[1, 0x60], whole), &first), None);
        let framed = [1, 8, 4, 0, 8, 0x03, 6, 0x32, 2, 0x70, 0, 0];
        assert_eq!(depth(chained(&[], whole), &framed), None);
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

    /// `mov [rsp+8],rbx; push rdi; sub rsp,20h` makes the frame its record
    /// tells of; the same record over other code, one whose operations lie
    /// before the first instruction and one that continues another row are
    /// those of a part.
    #[test]
    fn a_function_makes_the_frame_its_record_tells_of() {
        let code = [
            0x48, 0x89, 0x5c, 0x24, 8, 0x57, 0x48, 0x83, 0xec, 0x20, 0xc3,
        ];
        let entered = |codes: Vec<u8>, code: &[u8]| {
            pe_entered_by_call(0x5000, code, reader([(0x5000, codes)]))
        };
        let function = vec![1, 10, 4, 0, 10, 0x34, 6, 0, 10, 0x32, 6, 0x70];
        assert!(entered(function.clone(), &code));
        let mut other = code;
        other[5] = 0x56; // push rsi
        assert!(!entered(function.clone(), &other));
        assert!(!entered(function.clone(), &[0x90; 11]));
        assert!(!entered(vec![1, 0, 2, 0, 0, 0x32, 0, 0x70], &code));
        assert!(entered(vec![1, 0, 0, 0], &code));
        assert!(entered(
            vec![1, 4, 1, 0, 4, 0x42],
            &[0x48, 0x83, 0xec, 0x28]
        ));
        // A machine frame: an interrupt pushed what lies above.
        assert!(!entered(vec![1, 0, 1, 0, 0, 0x0a], &code));
        let mut chained = function;
        chained[0] = 1 | 4 << 3;
        chained.extend([0, 0x20, 0, 0, 0x50, 0x20, 0, 0, 0, 0x50, 0, 0]);
        assert!(!entered(chained, &code));
    }
}
