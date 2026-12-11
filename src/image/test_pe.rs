//! Synthetic AMD64 PE32+ images for tests, with an exception directory that
//! may begin with many small rows: enough to pass a metadata read budget
//! that a reader spending a read on every row would run out of.

use std::path::PathBuf;

use anyhow::Result;

use super::Image;

pub(crate) const IMAGE_BASE: u64 = 0x1_4000_0000;
/// Where the filler functions start, two bytes each (`ret`, `int3`). The
/// image's own sections lie above them.
pub(crate) const FILLER_RVA: u32 = 0x1000;
/// More rows than about 32,000, past which a read for each row's unwind
/// header and one for its record exhaust 65,536 reads.
pub(crate) const FILLERS: u32 = 40_000;
/// A version 1 unwind record with no codes, for a leaf function.
const LEAF_UNWIND: [u8; 8] = [1, 0, 0, 0, 0, 0, 0, 0];
const SECTION_ALIGNMENT: u32 = 0x1000;
const FILE_ALIGNMENT: u32 = 0x200;
const HEADERS: u32 = 0x400;
const CODE: u32 = 0x6000_0020;
const READ_ONLY_DATA: u32 = 0x4000_0040;

pub(crate) struct Section {
    pub(crate) name: &'static str,
    pub(crate) rva: u32,
    pub(crate) bytes: Vec<u8>,
    pub(crate) executable: bool,
}

/// An image of `sections` whose exception directory holds `rows` (begin,
/// end and unwind RVA; `None` for a leaf record the image provides), after
/// `fillers` filler rows when there are any. The sections are given in
/// ascending address order, above the fillers.
pub(crate) fn image(
    sections: &[Section],
    rows: &[(u32, u32, Option<u32>)],
    fillers: u32,
) -> Vec<u8> {
    let table_rva = sections
        .iter()
        .map(|section| section.rva + section.bytes.len() as u32)
        .max()
        .unwrap_or(SECTION_ALIGNMENT)
        .next_multiple_of(SECTION_ALIGNMENT);
    let leaf = table_rva + 12 * rows.len() as u32;
    let mut table = Vec::new();
    for &(begin, end, unwind) in rows {
        for word in [begin, end, unwind.unwrap_or(leaf)] {
            table.extend_from_slice(&word.to_le_bytes());
        }
    }
    table.extend_from_slice(&LEAF_UNWIND);
    let mut all: Vec<(&str, u32, &[u8], u32)> = sections
        .iter()
        .map(|section| {
            let flags = if section.executable {
                CODE
            } else {
                READ_ONLY_DATA
            };
            (section.name, section.rva, &section.bytes[..], flags)
        })
        .collect();
    all.push((".pdata", table_rva, &table, READ_ONLY_DATA));
    let mut bytes = headers(&all);
    directory(&mut bytes, table_rva, 12 * rows.len() as u32);
    with_fillers(bytes, fillers)
}

/// `bytes`, a PE32+ image whose sections all lie above the fillers and
/// whose headers have room for two more section headers, with `fillers`
/// filler functions in a code section of their own, and an exception
/// directory, in a read-only section after the others, that holds a row
/// for each filler before the image's own rows.
pub(crate) fn with_fillers(mut bytes: Vec<u8>, fillers: u32) -> Vec<u8> {
    if fillers == 0 {
        return bytes;
    }
    let pe = u32_at(&bytes, 0x3c) as usize;
    let count = u16::from_le_bytes([bytes[pe + 6], bytes[pe + 7]]) as usize;
    let optional = pe + 24;
    let table = optional + u16::from_le_bytes([bytes[pe + 20], bytes[pe + 21]]) as usize;
    let header = |index: usize| table + 40 * index;
    let lowest = (0..count)
        .map(|index| u32_at(&bytes, header(index) + 12))
        .min()
        .unwrap();
    let code_size = 2 * fillers;
    assert!(FILLER_RVA + code_size.next_multiple_of(SECTION_ALIGNMENT) <= lowest);
    assert!(header(count + 2) as u32 <= u32_at(&bytes, optional + 60));
    let exception = optional + 112 + 8 * 3;
    let (old_rva, old_size) = (u32_at(&bytes, exception), u32_at(&bytes, exception + 4));
    let old_rows = if old_size > 0 {
        let at = file_offset(&bytes, old_rva);
        bytes[at..at + old_size as usize].to_vec()
    } else {
        Vec::new()
    };
    let table_rva = u32_at(&bytes, optional + 56).next_multiple_of(SECTION_ALIGNMENT);
    let leaf = table_rva + 12 * fillers + old_size;
    let mut rows = Vec::with_capacity(leaf as usize - table_rva as usize + LEAF_UNWIND.len());
    for index in 0..fillers {
        let begin = FILLER_RVA + 2 * index;
        for word in [begin, begin + 2, leaf] {
            rows.extend_from_slice(&word.to_le_bytes());
        }
    }
    rows.extend_from_slice(&old_rows);
    rows.extend_from_slice(&LEAF_UNWIND);
    let code = [0xc3, 0xcc].repeat(fillers as usize);

    let place = |bytes: &mut Vec<u8>, data: &[u8]| -> u32 {
        bytes.resize(
            (bytes.len() as u32).next_multiple_of(FILE_ALIGNMENT) as usize,
            0,
        );
        let at = bytes.len() as u32;
        bytes.extend_from_slice(data);
        bytes.resize(
            (bytes.len() as u32).next_multiple_of(FILE_ALIGNMENT) as usize,
            0,
        );
        at
    };
    let code_at = place(&mut bytes, &code);
    let rows_at = place(&mut bytes, &rows);
    // The filler section has the lowest address: its header goes first.
    bytes.copy_within(header(0)..header(count), header(1));
    section_header(
        &mut bytes,
        header(0),
        ".fill",
        FILLER_RVA,
        code_size,
        code_at,
        CODE,
    );
    section_header(
        &mut bytes,
        header(count + 1),
        ".xpdata",
        table_rva,
        rows.len() as u32,
        rows_at,
        READ_ONLY_DATA,
    );
    put16(&mut bytes, pe + 6, count as u16 + 2);
    let image_size = (table_rva + rows.len() as u32).next_multiple_of(SECTION_ALIGNMENT);
    put32(&mut bytes, optional + 56, image_size);
    directory(&mut bytes, table_rva, 12 * fillers + old_size);
    bytes
}

/// An image with a function of 9,000 `nop`s and a `ret` (longer than
/// 8,192 instructions could be) and a one-byte function, each with a row of
/// its own after `fillers` filler rows. Returns the image and the two
/// entries.
pub(crate) fn long_and_short(fillers: u32) -> (Vec<u8>, u64, u64) {
    const LONG: u32 = 0x20000;
    const SHORT: u32 = 0x23000;
    let mut code = vec![0x90_u8; 9000];
    code.push(0xc3);
    code.resize((SHORT - LONG) as usize, 0xcc);
    code.push(0xc3);
    let text = Section {
        name: ".text",
        rva: LONG,
        bytes: code,
        executable: true,
    };
    let rows = [(LONG, LONG + 9001, None), (SHORT, SHORT + 1, None)];
    (
        image(&[text], &rows, fillers),
        IMAGE_BASE + u64::from(LONG),
        IMAGE_BASE + u64::from(SHORT),
    )
}

/// The image of `bytes`, opened from a file removed when it is dropped.
pub(crate) struct Opened {
    pub(crate) image: Image,
    path: PathBuf,
}

impl Drop for Opened {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

pub(crate) fn open(bytes: &[u8], name: &str) -> Result<Opened> {
    let path = std::env::temp_dir().join(format!("zword-test-pe-{name}-{}", std::process::id()));
    std::fs::write(&path, bytes)?;
    Ok(Opened {
        image: Image::open(&path)?,
        path,
    })
}

fn headers(sections: &[(&str, u32, &[u8], u32)]) -> Vec<u8> {
    const OPTIONAL: usize = 0x98;
    const TABLE: usize = OPTIONAL + 240;
    let mut bytes = vec![0_u8; HEADERS as usize];
    bytes[..2].copy_from_slice(b"MZ");
    put32(&mut bytes, 0x3c, 0x80);
    bytes[0x80..0x84].copy_from_slice(b"PE\0\0");
    put16(&mut bytes, 0x84, 0x8664);
    put16(&mut bytes, 0x86, sections.len() as u16);
    put16(&mut bytes, 0x94, 240);
    put16(&mut bytes, 0x96, 0x2022); // executable, large address aware, DLL
    put16(&mut bytes, OPTIONAL, 0x20b);
    bytes[OPTIONAL + 24..OPTIONAL + 32].copy_from_slice(&IMAGE_BASE.to_le_bytes());
    put32(&mut bytes, OPTIONAL + 32, SECTION_ALIGNMENT);
    put32(&mut bytes, OPTIONAL + 36, FILE_ALIGNMENT);
    put32(&mut bytes, OPTIONAL + 60, HEADERS);
    put32(&mut bytes, OPTIONAL + 108, 16);
    let mut end = 0;
    for (index, &(name, rva, data, flags)) in sections.iter().enumerate() {
        let at = bytes.len() as u32;
        bytes.extend_from_slice(data);
        bytes.resize(
            (bytes.len() as u32).next_multiple_of(FILE_ALIGNMENT) as usize,
            0,
        );
        section_header(
            &mut bytes,
            TABLE + 40 * index,
            name,
            rva,
            data.len() as u32,
            at,
            flags,
        );
        end = end.max(rva + data.len() as u32);
    }
    put32(
        &mut bytes,
        OPTIONAL + 56,
        end.next_multiple_of(SECTION_ALIGNMENT),
    );
    bytes
}

fn section_header(
    bytes: &mut [u8],
    at: usize,
    name: &str,
    rva: u32,
    size: u32,
    raw: u32,
    flags: u32,
) {
    bytes[at..at + 40].fill(0);
    bytes[at..at + name.len()].copy_from_slice(name.as_bytes());
    put32(bytes, at + 8, size);
    put32(bytes, at + 12, rva);
    put32(bytes, at + 16, size.next_multiple_of(FILE_ALIGNMENT));
    put32(bytes, at + 20, raw);
    put32(bytes, at + 36, flags);
}

fn directory(bytes: &mut [u8], rva: u32, size: u32) {
    let pe = u32_at(bytes, 0x3c) as usize;
    let at = pe + 24 + 112 + 8 * 3;
    put32(bytes, at, rva);
    put32(bytes, at + 4, size);
}

fn file_offset(bytes: &[u8], rva: u32) -> usize {
    let pe = u32_at(bytes, 0x3c) as usize;
    let count = u16::from_le_bytes([bytes[pe + 6], bytes[pe + 7]]) as usize;
    let table = pe + 24 + u16::from_le_bytes([bytes[pe + 20], bytes[pe + 21]]) as usize;
    (0..count)
        .map(|index| table + 40 * index)
        .find_map(|at| {
            let (start, size, raw) = (
                u32_at(bytes, at + 12),
                u32_at(bytes, at + 8),
                u32_at(bytes, at + 20),
            );
            (start..start + size)
                .contains(&rva)
                .then(|| (raw + rva - start) as usize)
        })
        .expect("an RVA inside a section")
}

fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap())
}

fn put16(bytes: &mut [u8], at: usize, value: u16) {
    bytes[at..at + 2].copy_from_slice(&value.to_le_bytes());
}

fn put32(bytes: &mut [u8], at: usize, value: u32) {
    bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
}
