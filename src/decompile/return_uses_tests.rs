//! Tests of the return-types layer: the caller index on hand-assembled
//! x86-64 bytes, and the layer's change to synthetic functions.

use std::sync::Arc;

use super::*;
use crate::decompile::calls::{Callee, CalleeSource, Prototype};
use crate::decompile::emit::tests::{check_citations, side};
use crate::decompile::pipeline::{self, Output};
use crate::decompile::profile;
use crate::decompile::return_type::ReturnTypeStatus;
use crate::decompile::ssa_build::tests::{
    absolute, constant, instruction, memory, read, straight_line, write,
};
use crate::ir::{CallConvention, ControlTarget, Effect, LiftStatus};

/// The function the tests ask about, at `base + 0x100`: `ret`.
const CALLEE: u64 = 0x100;

/// Executable bytes from `base`: a `call` of `base + CALLEE` at `base`
/// followed by `after`, the callee's `ret`, and `extra` bytes at offsets
/// from `base`; int3 everywhere else.
fn code(base: u64, after: &[u8], extra: &[(u64, &[u8])]) -> Vec<(u64, Vec<u8>)> {
    let mut bytes = vec![0xcc_u8; 0x200];
    // call rel32: the displacement from the call's end (base + 5).
    let displacement = (CALLEE as i64 - 5) as i32;
    bytes[0] = 0xe8;
    bytes[1..5].copy_from_slice(&displacement.to_le_bytes());
    bytes[5..5 + after.len()].copy_from_slice(after);
    bytes[CALLEE as usize] = 0xc3;
    for (offset, extra) in extra {
        let offset = *offset as usize;
        bytes[offset..offset + extra.len()].copy_from_slice(extra);
    }
    vec![(base, bytes)]
}

/// The unread-result answer for `base + CALLEE` of an ELF image at a
/// position-independent base.
fn answer(after: &[u8], extra: &[(u64, &[u8])]) -> Option<UnreadResult> {
    CallerIndex::scan(code(0x1000, after, extra), &[], None, 0).unread_result(0x1000 + CALLEE)
}

/// A `call` at `from` of `to`, as bytes.
fn call(from: u64, to: u64) -> [u8; 5] {
    let displacement = (to as i64 - (from as i64 + 5)) as i32;
    let mut bytes = [0xe8, 0, 0, 0, 0];
    bytes[1..].copy_from_slice(&displacement.to_le_bytes());
    bytes
}

#[test]
fn a_caller_that_overwrites_the_result_leaves_it_unread() {
    // call f; xor eax, eax; ret
    let unread = answer(&[0x31, 0xc0, 0xc3], &[]).expect("unread");
    assert_eq!(unread.calls, [0x1000]);
    assert!(unread.jumps.is_empty());
    // XMM0 may still hold what the callee left at the caller's return.
    assert!(unread.float_handed_on);
    // call f; mov eax, 1; ret
    assert!(answer(&[0xb8, 1, 0, 0, 0, 0xc3], &[]).is_some());
    // call f; nop dword [rax]; xor eax, eax; ret: a nop reads nothing.
    assert!(answer(&[0x0f, 0x1f, 0x00, 0x31, 0xc0, 0xc3], &[]).is_some());
    // call f; L: jmp L: no path reads.
    let looping = answer(&[0xeb, 0xfe], &[]).expect("unread");
    assert!(!looping.float_handed_on);
}

#[test]
fn any_read_of_a_result_register_is_a_use() {
    // call f; mov rbx, rax
    assert_eq!(answer(&[0x48, 0x89, 0xc3, 0xc3], &[]), None);
    // call f; test al, al: a part of RAX.
    assert_eq!(answer(&[0x84, 0xc0, 0xc3], &[]), None);
    // call f; mov rcx, rdx: the high half of a 128-bit result.
    assert_eq!(answer(&[0x48, 0x89, 0xd1, 0x31, 0xc0, 0xc3], &[]), None);
    // call f; movaps xmm1, xmm0: a floating-point result.
    assert_eq!(answer(&[0x0f, 0x28, 0xc8, 0x31, 0xc0, 0xc3], &[]), None);
    // call f; ret: the caller hands the result on.
    assert_eq!(answer(&[0xc3], &[]), None);
    // call f; syscall: the system call number is in RAX.
    assert_eq!(answer(&[0x0f, 0x05], &[]), None);
    // call f; jmp rcx: where it goes is not known.
    assert_eq!(answer(&[0xff, 0xe1], &[]), None);
    // call f; cmove eax, ecx; ret: a conditional move may keep RAX.
    assert_eq!(answer(&[0x0f, 0x44, 0xc1, 0xc3], &[]), None);
}

#[test]
fn every_path_after_the_call_is_followed() {
    // call f; test ecx, ecx; je +3; mov rbx, rax; xor eax, eax; ret
    assert_eq!(
        answer(
            &[0x85, 0xc9, 0x74, 0x03, 0x48, 0x89, 0xc3, 0x31, 0xc0, 0xc3],
            &[]
        ),
        None
    );
    // The branch skips the read instead: the fallthrough still reads.
    assert_eq!(
        answer(
            &[0x85, 0xc9, 0x75, 0x03, 0x48, 0x89, 0xc3, 0x31, 0xc0, 0xc3],
            &[]
        ),
        None
    );
    // Both arms overwrite RAX first.
    assert!(answer(&[0x85, 0xc9, 0x74, 0x02, 0x31, 0xc0, 0x31, 0xc0, 0xc3], &[]).is_some());
}

#[test]
fn a_callee_that_keeps_rax_hands_the_result_on() {
    // call f; call g; ret, where g overwrites RAX: the caller returns g's.
    let overwrite: &[u8] = &[0xb8, 1, 0, 0, 0, 0xc3];
    let after = call(0x1005, 0x1180);
    let mut caller = after.to_vec();
    caller.push(0xc3);
    assert!(answer(&caller, &[(0x180, overwrite)]).is_some());
    // g = `cmp rcx, 0; ret` keeps RAX (`__security_check_cookie`): the
    // caller returns f's result.
    let keep: &[u8] = &[0x48, 0x83, 0xf9, 0x00, 0xc3];
    assert_eq!(answer(&caller, &[(0x180, keep)]), None);
    // g = `mov [rcx], rax; ...`: g reads it.
    let read_it: &[u8] = &[0x48, 0x89, 0x01, 0x31, 0xc0, 0xc3];
    assert_eq!(answer(&caller, &[(0x180, read_it)]), None);
    // A call through a pointer overwrites it under the convention.
    let mut through = vec![0xff, 0x15, 0, 0, 0, 0];
    through.push(0xc3);
    assert!(answer(&through, &[]).is_some());
}

/// Code that clears call-used registers before its returns: returns after
/// clears of a register that never holds a result (RDI, R9 with a REX
/// prefix, ESI written `33 /r`, past a `pop`) count, at least two of them;
/// clears of RAX, RDX or XMM0 alone do not.
#[test]
fn code_that_clears_call_used_registers_is_seen() {
    let clears = |returns: &[(u64, &[u8])]| {
        CallerIndex::scan(code(0x1000, &[0x31, 0xc0, 0xc3], returns), &[], None, 0)
            .clears_call_used()
    };
    let rdi: &[u8] = &[0x31, 0xc0, 0x31, 0xff, 0xc3];
    let r9: &[u8] = &[0x31, 0xd2, 0x45, 0x31, 0xc9, 0x5d, 0xc3];
    let esi: &[u8] = &[0x33, 0xf6, 0xc3];
    let results: &[u8] = &[0x31, 0xc0, 0x31, 0xd2, 0x66, 0x0f, 0xef, 0xc0, 0xc3];
    assert!(!clears(&[]));
    assert!(!clears(&[(0x100, rdi)]));
    assert!(clears(&[(0x100, rdi), (0x120, r9)]));
    assert!(clears(&[(0x100, esi), (0x120, r9)]));
    assert!(!clears(&[(0x100, results), (0x120, results)]));
    // `xor r9d, ecx` is no clear.
    let mixed: &[u8] = &[0x41, 0x31, 0xc9, 0xc3];
    assert!(!clears(&[(0x100, mixed), (0x120, rdi)]));
    // XMM clears after the general ones: `vxorps xmm1, xmm1, xmm1`,
    // `vpxor xmm9, xmm9, xmm9` (three-byte VEX), `xorpd xmm0, xmm0`.
    let vex: &[u8] = &[0x31, 0xff, 0xc5, 0xf0, 0x57, 0xc9, 0xc3];
    let vex3: &[u8] = &[0x31, 0xf6, 0xc4, 0x41, 0x31, 0xef, 0xc9, 0xc3];
    let xorpd: &[u8] = &[0x31, 0xff, 0x66, 0x0f, 0x57, 0xc0, 0xc3];
    assert!(clears(&[(0x100, vex), (0x120, vex3)]));
    assert!(clears(&[(0x100, xorpd), (0x120, vex)]));
    // `vxorps xmm1, xmm2, xmm1` is no clear.
    let other: &[u8] = &[0x31, 0xff, 0xc5, 0xe8, 0x57, 0xc9, 0xc3];
    assert!(!clears(&[(0x100, other), (0x120, rdi)]));
}

#[test]
fn a_function_whose_address_may_be_taken_has_no_answer() {
    // lea rcx, [rip + f] at 0x1010.
    let displacement = (CALLEE as i64 - 0x17) as i32;
    let mut lea = vec![0x48, 0x8d, 0x0d];
    lea.extend_from_slice(&displacement.to_le_bytes());
    assert_eq!(answer(&[0x31, 0xc0, 0xc3], &[(0x10, &lea)]), None);
    // movabs rcx, f
    let mut movabs = vec![0x48, 0xb9];
    movabs.extend_from_slice(&(0x1000 + CALLEE).to_le_bytes());
    assert_eq!(answer(&[0x31, 0xc0, 0xc3], &[(0x10, &movabs)]), None);
    // A pointer in the data.
    let data = vec![(0x3000, (0x1000 + CALLEE).to_le_bytes().to_vec())];
    let index = CallerIndex::scan(code(0x1000, &[0x31, 0xc0, 0xc3], &[]), &data, None, 0);
    assert_eq!(index.unread_result(0x1000 + CALLEE), None);
}

/// The words of a mapped ELF header and program header table take no
/// address: the code segment's program header names its first function.
#[test]
fn the_mapped_elf_headers_take_no_address() {
    let mut header = vec![0u8; 0x40 + 0x38];
    header[..6].copy_from_slice(b"\x7fELF\x02\x01");
    header[0x20..0x28].copy_from_slice(&0x40u64.to_le_bytes());
    header[0x36..0x38].copy_from_slice(&0x38u16.to_le_bytes());
    header[0x38..0x3a].copy_from_slice(&1u16.to_le_bytes());
    // p_vaddr and p_paddr of the one program header.
    header[0x50..0x58].copy_from_slice(&(0x1000 + CALLEE).to_le_bytes());
    header[0x58..0x60].copy_from_slice(&(0x1000 + CALLEE).to_le_bytes());
    let words: HashSet<u64> = elf_header_words(0, &header).into_iter().collect();
    assert!(words.contains(&0x50) && words.contains(&0x58) && words.contains(&0x74));
    assert!(!words.contains(&0x78));
    let scanned = |skipped: &HashSet<u64>| {
        CallerIndex::scan_skipping(
            code(0x1000, &[0x31, 0xc0, 0xc3], &[]),
            &[(0, header.clone())],
            None,
            0,
            skipped,
            &HashSet::new(),
        )
        .unread_result(0x1000 + CALLEE)
    };
    assert!(scanned(&words).is_some());
    // Not skipped, the same words are a pointer.
    assert_eq!(scanned(&HashSet::new()), None);
    // Without the magic the bytes are data.
    let mut plain = header.clone();
    plain[0] = 0;
    assert!(elf_header_words(0, &plain).is_empty());
}

#[test]
fn a_32_bit_immediate_takes_an_address_only_at_a_fixed_low_base() {
    // mov edi, f at a fixed base below 4 GiB.
    let base = 0x40_1000;
    let mut mov = vec![0xbf];
    mov.extend_from_slice(&((base + CALLEE) as u32).to_le_bytes());
    let fixed = CallerIndex::scan(
        code(base, &[0x31, 0xc0, 0xc3], &[(0x10, &mov)]),
        &[],
        None,
        0x40_0000,
    );
    assert_eq!(fixed.unread_result(base + CALLEE), None);
    // The same bytes in a position-independent image are a small number.
    let mut small = vec![0xbf];
    small.extend_from_slice(&((0x1000 + CALLEE) as u32).to_le_bytes());
    assert!(answer(&[0x31, 0xc0, 0xc3], &[(0x10, &small)]).is_some());
}

#[test]
fn a_pe_relative_address_takes_it_outside_the_exception_directory() {
    let base = 0x1_4000_0000_u64;
    let rva = (0x1000 + CALLEE) as u32;
    let layout = |directory: Option<std::ops::Range<u64>>| PeLayout {
        image_base: base,
        exception_directory: directory,
        base_relocations: None,
        debug_directory: None,
        load_config: None,
    };
    let data = vec![(base + 0x3000, rva.to_le_bytes().to_vec())];
    let code = || code(base + 0x1000, &[0x31, 0xc0, 0xc3], &[]);
    let entry = base + 0x1000 + CALLEE;
    // An export, an unwind handler, an exception table: unknown callers.
    let index = CallerIndex::scan(code(), &data, Some(&layout(None)), base);
    assert_eq!(index.unread_result(entry), None);
    // A row of the exception directory names the function's extent.
    let pdata = Some(base + 0x3000..base + 0x300c);
    let index = CallerIndex::scan(code(), &data, Some(&layout(pdata)), base);
    assert_eq!(
        index.unread_result(entry).map(|unread| unread.calls),
        Some(vec![base + 0x1000])
    );
}

#[test]
fn pe_unwind_records_and_exception_ranges_take_no_address() {
    let base = 0x1_4000_0000_u64;
    let entry = base + 0x1000 + CALLEE;
    let code = || code(base + 0x1000, &[0x31, 0xc0, 0xc3], &[]);
    let words = |words: &[(u64, u32)]| {
        let mut bytes = vec![0_u8; 0x500];
        for &(offset, word) in words {
            bytes[offset as usize..offset as usize + 4].copy_from_slice(&word.to_le_bytes());
        }
        vec![(base + 0x3000, bytes)]
    };
    let layout = PeLayout {
        image_base: base,
        exception_directory: Some(base + 0x3000..base + 0x3018),
        base_relocations: None,
        debug_directory: None,
        load_config: None,
    };
    let f = 0x1100_u32;
    let handler = 0x1150_u32;
    // Two rows: the function, with a C++ handler, and a part chained to it.
    let rows: &[(u64, u32)] = &[
        (0x0, f),
        (0x4, f + 1),
        (0x8, 0x3100),
        (0xc, 0x1180),
        (0x10, 0x1190),
        (0x14, 0x3200),
        // UNWIND_INFO version 1, UNW_FLAG_EHANDLER, no codes; handler,
        // then the FuncInfo's address.
        (0x100, 1 | 1 << 3),
        (0x104, handler),
        (0x108, 0x3300),
        // UNWIND_INFO version 1, UNW_FLAG_CHAININFO: the first row again.
        (0x200, 1 | 4 << 3),
        (0x204, f),
        (0x208, f + 1),
        (0x20c, 0x3100),
        // FuncInfo: one instruction-to-state row naming the entry.
        (0x310, 0),
        (0x314, 1),
        (0x318, 0x3400),
        (0x400, f),
        (0x404, u32::MAX),
    ];
    let mut magic = rows.to_vec();
    magic.push((0x300, 0x1993_0522));
    let index = CallerIndex::scan(code(), &words(&magic), Some(&layout), base);
    assert!(!index.may_be_taken(entry));
    assert!(index.may_be_taken(base + u64::from(handler)));
    assert_eq!(
        index.unread_result(entry).map(|unread| unread.calls),
        Some(vec![base + 0x1000])
    );
    // Without the FuncInfo magic the row is a word like any other.
    let index = CallerIndex::scan(code(), &words(rows), Some(&layout), base);
    assert!(index.may_be_taken(entry));
    // A row count the data cannot hold (4M rows of 8 bytes in a section
    // of 0x500) is not read: no row is skipped, and nothing is allocated
    // for it.
    let mut huge = magic.clone();
    huge.retain(|&(offset, _)| offset != 0x314);
    huge.push((0x314, 1 << 22));
    let index = CallerIndex::scan(code(), &words(&huge), Some(&layout), base);
    assert!(index.may_be_taken(entry));
    // The last row the section holds is still read.
    let mut fits = magic.clone();
    fits.retain(|&(offset, _)| offset != 0x314);
    fits.push((0x314, 0x20));
    let index = CallerIndex::scan(code(), &words(&fits), Some(&layout), base);
    assert!(!index.may_be_taken(entry));

    // A C scope table: begin and end name the function's code; the filter
    // and the target stay references.
    let scope: &[(u64, u32)] = &[
        (0x0, f),
        (0x4, f + 1),
        (0x8, 0x3100),
        (0x100, 1 | 1 << 3),
        (0x104, 0x1170),
        (0x108, 1),
        (0x10c, f),
        (0x110, f + 1),
        (0x114, handler),
        (0x118, 0x1160),
    ];
    let index = CallerIndex::scan(code(), &words(scope), Some(&layout), base);
    assert!(!index.may_be_taken(entry));
    assert!(index.may_be_taken(base + u64::from(handler)));
    assert!(index.may_be_taken(base + 0x1160));
    // A row beginning outside the function is not its scope table.
    let mut outside = scope.to_vec();
    outside[6] = (0x10c, 0x1050);
    outside[7] = (0x110, f);
    let index = CallerIndex::scan(code(), &words(&outside), Some(&layout), base);
    assert!(index.may_be_taken(entry));
}

#[test]
fn jumps_to_the_entry_are_listed() {
    // jmp f at 0x1040 (rel32) and jmp short f at 0x10f0.
    let jump = {
        let displacement = (CALLEE as i64 - 0x45) as i32;
        let mut bytes = vec![0xe9];
        bytes.extend_from_slice(&displacement.to_le_bytes());
        bytes
    };
    let short: &[u8] = &[0xeb, (CALLEE as i64 - 0xf2) as u8];
    let unread = answer(&[0x31, 0xc0, 0xc3], &[(0x40, &jump), (0xf0, short)]).expect("unread");
    assert_eq!(unread.jumps, [0x1040, 0x10f0]);
    // A function nothing calls has no answer.
    let index = CallerIndex::scan(code(0x1000, &[0x31, 0xc0, 0xc3], &[]), &[], None, 0);
    assert_eq!(index.unread_result(0x1180), None);
}

#[test]
fn too_many_call_sites_give_no_answer() {
    let mut bytes = vec![0xcc_u8; 0x1000];
    let target = 0xf00_u64;
    bytes[target as usize] = 0xc3;
    for site in 0..=MAX_CALL_SITES as u64 {
        let at = site * 8;
        bytes[at as usize..at as usize + 5].copy_from_slice(&call(at, target));
        bytes[at as usize + 5..at as usize + 8].copy_from_slice(&[0x31, 0xc0, 0xc3]);
    }
    let index = CallerIndex::scan(vec![(0, bytes.clone())], &[], None, 0);
    assert_eq!(index.unread_result(target), None);
    // One site fewer is answered.
    bytes[(MAX_CALL_SITES * 8)..(MAX_CALL_SITES * 8 + 5)].copy_from_slice(&[0xcc; 5]);
    let index = CallerIndex::scan(vec![(0, bytes)], &[], None, 0);
    assert_eq!(
        index.unread_result(target).map(|unread| unread.calls.len()),
        Some(MAX_CALL_SITES)
    );
}

/// A `jmp rel32` at `from` to `to`, as bytes.
fn jmp(from: u64, to: u64) -> [u8; 5] {
    let mut bytes = call(from, to);
    bytes[0] = 0xe9;
    bytes
}

/// An index of `pieces` (offset from 0x1000, bytes) in int3 padding, with
/// the unwind rows `rows` (offsets from 0x1000), each its own function.
fn functions(pieces: &[(u64, Vec<u8>)], rows: &[(u64, u64)]) -> CallerIndex {
    let mut bytes = vec![0xcc_u8; 0x200];
    for (offset, piece) in pieces {
        bytes[*offset as usize..*offset as usize + piece.len()].copy_from_slice(piece);
    }
    let mut index = CallerIndex::scan(vec![(0x1000, bytes)], &[], None, 0);
    index.set_rows(
        rows.iter()
            .map(|&(start, end)| (0x1000 + start, 0x1000 + end, Some(0x1000 + start)))
            .collect(),
    );
    index
}

/// The function at 0x1000 has a second row at 0x1040, which it jumps to; the
/// one at 0x1100 is another.
#[test]
fn a_row_is_entered_by_others_only_where_an_instruction_goes_there() {
    let entered = |other: Vec<u8>| {
        let pieces = [(0, jmp(0x1000, 0x1040).to_vec()), (0x100, other)];
        let mut index = functions(&pieces, &[]);
        let rows = [(0x1000, 0x1040), (0x1040, 0x1080), (0x1100, 0x1140)];
        let row = |(start, end)| {
            (
                start,
                end,
                Some(if end == 0x1140 { 0x1100 } else { 0x1000 }),
            )
        };
        index.set_rows(rows.map(row).to_vec());
        assert!(!index.entered_only_by(0x1000, (0x1040, 0x1100)), "no row");
        !index.entered_only_by(0x1000, (0x1040, 0x1080))
    };
    assert!(!entered(vec![0xc3]));
    assert!(entered(then(&[0x90], &jmp(0x1101, 0x1050))));
    assert!(entered(then(&[0x90], &call(0x1101, 0x1040))));
    // The same bytes as the number of `mov rax, imm64`.
    let number = then(&[0x48, 0xb8], &jmp(0x1102, 0x1050));
    assert!(!entered(then(&number, &[0, 0, 0, 0xc3])));
}

/// `bytes` followed by `tail`.
fn then(bytes: &[u8], tail: &[u8]) -> Vec<u8> {
    [bytes, tail].concat()
}

/// Rows of the wrapper chain: M at 0x00, B at 0x40, C at 0x80, D at 0x100,
/// J at 0x180.
const CHAIN_ROWS: &[(u64, u64)] = &[
    (0x00, 0x40),
    (0x40, 0x80),
    (0x80, 0xc0),
    (0x100, 0x140),
    (0x180, 0x1a0),
];

/// M: `call B; <after>`; B: `call C; ret`; C: `call D; ret`; D: `ret`.
fn chain(after: &[u8], extra: &[(u64, Vec<u8>)]) -> CallerIndex {
    let mut pieces = vec![
        (0x00, then(&call(0x1000, 0x1040), after)),
        (0x40, then(&call(0x1040, 0x1080), &[0xc3])),
        (0x80, then(&call(0x1080, 0x1100), &[0xc3])),
        (0x100, vec![0xc3]),
    ];
    pieces.extend(extra.iter().cloned());
    functions(&pieces, CHAIN_ROWS)
}

#[test]
fn a_result_handed_on_to_callers_that_ignore_it_is_unread() {
    // The outermost caller overwrites RAX: D's result passes through C and
    // B and is never read.
    let index = chain(&[0x31, 0xc0, 0xc3], &[]);
    let unread = index.unread_result(0x1100).expect("unread");
    assert_eq!(unread.calls, [0x1080]);
    assert_eq!(unread.via, [0x1080]);
    assert_eq!(index.unread_result(0x1080).expect("unread").via, [0x1040]);
    assert!(index.unread_result(0x1040).expect("unread").via.is_empty());
    // The outermost caller reads it: none of the three is answered.
    let index = chain(&[0x48, 0x89, 0xc3, 0xc3], &[]);
    for entry in [0x1040, 0x1080, 0x1100] {
        assert_eq!(index.unread_result(entry), None, "{entry:x}");
    }
    // Without unwind rows a hand-on is a read, as before.
    let bytes = |index: &CallerIndex| index.code.clone();
    let plain = CallerIndex::scan(bytes(&chain(&[0x31, 0xc0, 0xc3], &[])), &[], None, 0);
    assert_eq!(plain.unread_result(0x1100), None);
    assert!(plain.unread_result(0x1040).is_some());
}

#[test]
fn a_function_entered_past_its_entry_takes_no_hand_on() {
    // J jumps to B's `ret`, past B's entry: B's code may run in J's frame.
    let index = chain(
        &[0x31, 0xc0, 0xc3],
        &[(0x180, jmp(0x1180, 0x1045).to_vec())],
    );
    assert_eq!(index.unread_result(0x1100), None);
    assert_eq!(index.unread_result(0x1080), None);
    // B itself hands nothing on: its answer is unchanged.
    assert!(index.unread_result(0x1040).is_some());
    // A return in another function's rows than the call's is a read.
    let index = functions(
        &[
            (0x00, then(&call(0x1000, 0x1040), &[0x31, 0xc0, 0xc3])),
            (0x40, then(&call(0x1040, 0x1100), &jmp(0x1045, 0x1080))),
            (0x80, vec![0xc3]),
            (0x100, vec![0xc3]),
        ],
        CHAIN_ROWS,
    );
    assert_eq!(index.unread_result(0x1100), None);
}

#[test]
fn functions_that_hand_a_result_to_each_other_are_answered_together() {
    // M: `call B; xor eax, eax; ret`; B: `call C; ret`; C: `call B; ret`.
    let index = functions(
        &[
            (0x00, then(&call(0x1000, 0x1040), &[0x31, 0xc0, 0xc3])),
            (0x40, then(&call(0x1040, 0x1080), &[0xc3])),
            (0x80, then(&call(0x1080, 0x1040), &[0xc3])),
        ],
        CHAIN_ROWS,
    );
    assert_eq!(index.unread_result(0x1080).expect("unread").via, [0x1040]);
    assert_eq!(index.unread_result(0x1040).expect("unread").via, [0x1080]);
    // A function that returns its own recursive call's result.
    let index = functions(
        &[
            (0x00, then(&call(0x1000, 0x1040), &[0x31, 0xc0, 0xc3])),
            (0x40, then(&call(0x1040, 0x1040), &[0xc3])),
        ],
        CHAIN_ROWS,
    );
    let unread = index.unread_result(0x1040).expect("unread");
    assert_eq!(unread.calls, [0x1000, 0x1040]);
    assert!(unread.via.is_empty());
}

#[test]
fn a_tail_call_hands_the_result_to_the_jumping_function() {
    // M: `call B; xor eax, eax; call D; xor eax, eax; ret`; B: `jmp D`.
    let mut m = then(&call(0x1000, 0x1040), &[0x31, 0xc0]);
    m.extend(call(0x1007, 0x1100));
    m.extend([0x31, 0xc0, 0xc3]);
    let pieces = |m: Vec<u8>| {
        vec![
            (0x00, m),
            (0x40, jmp(0x1040, 0x1100).to_vec()),
            (0x100, vec![0xc3]),
        ]
    };
    let index = functions(&pieces(m.clone()), CHAIN_ROWS);
    let unread = index.unread_result(0x1100).expect("unread");
    assert_eq!(unread.calls, [0x1007]);
    assert!(unread.jumps.is_empty());
    assert_eq!(unread.via, [0x1040]);
    // B's caller reads the result.
    m[5..7].copy_from_slice(&[0x50, 0x90]);
    let index = functions(&pieces(m), CHAIN_ROWS);
    assert_eq!(index.unread_result(0x1100), None);
}

#[test]
fn floating_point_result_registers_are_recognised() {
    let writes = |bytes: &[u8]| bytes_write_float(0x1000, bytes);
    // movaps xmm0, xmm1; cvtsi2sd xmm0, eax; vxorps ymm0, ymm0, ymm0; fldz
    assert!(writes(&[0x0f, 0x28, 0xc1]));
    assert!(writes(&[0xf2, 0x0f, 0x2a, 0xc0]));
    assert!(writes(&[0xc5, 0xfc, 0x57, 0xc0]));
    assert!(writes(&[0xd9, 0xee]));
    // movaps xmm1, xmm0 only reads it; mov eax, 1 is an integer.
    assert!(!writes(&[0x0f, 0x28, 0xc8]));
    assert!(!writes(&[0xb8, 1, 0, 0, 0]));
    // Bytes that do not decode count.
    assert!(writes(&[0x0f, 0xff]));
}

/// A block of instructions given by their bytes, at consecutive addresses
/// from `start`.
fn coded(start: u64, successors: &[u64], code: &[&str]) -> crate::ir::IrBlock {
    let mut address = start;
    let instructions = code
        .iter()
        .map(|hex| {
            let mut insn = instruction(address, LiftStatus::Exact, Vec::new());
            insn.bytes = (*hex).into();
            insn.size = (hex.len() / 2) as u32;
            address += insn.size as u64;
            insn
        })
        .collect();
    crate::ir::IrBlock {
        start,
        successors: successors.to_vec(),
        instructions,
    }
}

#[test]
fn a_write_of_rax_only_a_return_observes_is_a_result() {
    let dedicated = |blocks: Vec<crate::ir::IrBlock>| {
        let mut ir = straight_line(Vec::new());
        ir.blocks = blocks;
        writes_dedicated_result(&ir)
    };
    // call; mov eax, ebx; pop rbx; ret: the value kept across the call.
    assert!(dedicated(vec![coded(
        0,
        &[],
        &["e800000000", "89d8", "5b", "c3"]
    )]));
    // xor eax, eax; ret.
    assert!(dedicated(vec![coded(0, &[], &["31c0", "c3"])]));
    // mov eax, ebx; jmp; then pop rbx; ret in the next block.
    assert!(dedicated(vec![
        coded(0x10, &[0x20], &["89d8", "eb0c"]),
        coded(0x20, &[], &["5b", "c3"]),
    ]));
    // Counter-cases. The call's own result reaches the return.
    assert!(!dedicated(vec![coded(0, &[], &["e800000000", "c3"])]));
    // A load only a return observes: a result, or a discarded volatile
    // read (`void v(volatile int *p) { (void)*p; }`), so no evidence of
    // one. Before, it was counted as a result.
    assert!(!dedicated(vec![coded(0, &[], &["8b07", "c3"])]));
    // Nor is an exchange (an atomic exchange whose old value is dropped).
    assert!(!dedicated(vec![coded(0, &[], &["8707", "c3"])]));
    // A register pop.
    assert!(!dedicated(vec![coded(0, &[], &["58", "c3"])]));
    // The value is stored before the return: mov eax, 1; mov [rdi], eax.
    assert!(!dedicated(vec![coded(
        0,
        &[],
        &["b801000000", "8907", "c3"]
    )]));
    // The value is tested in the next block.
    assert!(!dedicated(vec![
        coded(0x10, &[0x20], &["89d8", "eb0c"]),
        coded(0x20, &[], &["85c0", "c3"]),
    ]));
    // xor eax, eax whose flags a branch reads.
    assert!(!dedicated(vec![
        coded(0x10, &[0x20, 0x14], &["31c0", "7400"]),
        coded(0x14, &[], &["c3"]),
        coded(0x20, &[], &["c3"]),
    ]));
    // A jump out of the function hands RAX on.
    assert!(!dedicated(vec![coded(0, &[], &["89d8", "e900010000"])]));
    // Bytes that do not decode give the conservative answer.
    assert!(dedicated(vec![coded(0, &[], &["0fff", "c3"])]));
}

// What the callers' answer makes of a function (`return_type::classify`).

/// A name source that answers the unread-result question, and documents
/// the function's own prototype when asked to.
struct Callers {
    unread: Option<UnreadResult>,
    documented: bool,
}

impl CalleeSource for Callers {
    fn prototype(&self, callee: &Callee<'_>) -> Option<Prototype> {
        if !self.documented || !matches!(callee, Callee::Address(_)) {
            return None;
        }
        let family = crate::decompile::protos::Family::for_format("elf")?;
        let found = crate::decompile::protos::lookup(family, None, "strlen")?;
        crate::decompile::callees::convert(found.prototype, "elf", "x86_64")
    }

    fn unread_result(&self, _address: u64) -> Option<Arc<UnreadResult>> {
        self.unread.clone().map(Arc::new)
    }
}

fn decompile(
    ir: &FunctionIr,
    source: &Callers,
    profile: &'static profile::SemanticProfile,
) -> Output {
    let options = crate::decompile::ssa_build::BuildOptions {
        call_results: true,
        ..Default::default()
    };
    pipeline::native(
        ir.clone(),
        Some(side("elf", "x86_64")),
        profile,
        &options,
        source,
    )
}

/// `rax = 0x4000; [0x6000] = rax; return`: what RAX holds at the return is
/// the last store's value.
fn leftover() -> FunctionIr {
    straight_line(vec![
        instruction(
            0x1000,
            LiftStatus::Exact,
            vec![write("rax", constant(0x4000))],
        ),
        instruction(
            0x1001,
            LiftStatus::Exact,
            vec![Effect::Write {
                destination: memory(absolute(0x6000), 64),
                value: read("rax"),
                zero_extend_upper: false,
            }],
        ),
        instruction(
            0x1002,
            LiftStatus::Exact,
            vec![Effect::Return { stack_pop_bytes: 0 }],
        ),
    ])
}

fn unread(calls: &[u64], jumps: &[u64]) -> Option<UnreadResult> {
    Some(UnreadResult {
        calls: calls.to_vec(),
        jumps: jumps.to_vec(),
        float_handed_on: false,
        float_passed: Vec::new(),
        float_width: Width::default(),
        lifecycle: Vec::new(),
        via: Vec::new(),
        reads: None,
        lifecycle_only: false,
        lifecycle_arrays: Vec::new(),
        registered: None,
    })
}

#[test]
fn a_result_no_caller_reads_is_inferred_void() {
    let ir = leftover();
    let source = Callers {
        unread: unread(&[0x5000, 0x5100], &[]),
        documented: false,
    };
    let before = decompile(&ir, &source, profile::before_return_types());
    let after = decompile(&ir, &source, profile::current());
    assert_eq!(after.decompilation.status, before.decompilation.status);
    check_citations("unread result", &after);
    let old = before.decompilation.text();
    let text = after.decompilation.text();
    // The function never names XMM0, so it may return its first double
    // argument as well: no type is claimed without the callers either.
    assert!(old.contains("return /*?*/ 0x4000;"), "{old}");
    assert!(!old.contains("void sub_"), "{old}");
    // The callers are evidence, not proof: the text keeps the value and
    // claims no type, and says what the type rests on.
    assert!(
        text.contains(
            "// return type: inferred void (RAX, or its first double argument unchanged; no caller reads RAX, RDX or XMM0)\n/*?*/ uint64_t sub_"
        ),
        "{text}"
    );
    assert!(text.contains("return /*?*/ 0x4000;"), "{text}");
    let returned = after
        .decompilation
        .return_type
        .as_ref()
        .expect("classified");
    assert_eq!(returned.status, ReturnTypeStatus::Inferred);
    assert_eq!(returned.ty.as_deref(), Some("void"));
    assert_eq!(
        returned.evidence,
        "RAX, or its first double argument unchanged; no caller reads RAX, RDX or XMM0"
    );
    // No library type says `void`.
    assert!(
        after
            .decompilation
            .library_types
            .as_ref()
            .and_then(|types| types.returns.as_ref())
            .is_none_or(|returns| returns.source != "callers"),
        "{text}"
    );
}

#[test]
fn a_function_only_the_loader_calls_is_inferred_void() {
    // Reached from `.init_array` alone, as far as the image shows: the
    // loader ignores what it leaves, but code may reach it through a
    // reference the scan does not see, so the text keeps the value.
    let ir = leftover();
    let mut answer = unread(&[], &[]).unwrap();
    answer.lifecycle = vec![0x3000];
    answer.lifecycle_only = true;
    answer.lifecycle_arrays = vec![".init_array".to_owned()];
    let source = Callers {
        unread: Some(answer.clone()),
        documented: false,
    };
    let after = decompile(&ir, &source, profile::current());
    let text = after.decompilation.text();
    assert!(
        text.contains(
            "// return type: inferred void (RAX, or its first double argument unchanged; called only by the loader from its .init_array as far as the image shows)\n/*?*/ uint64_t sub_"
        ),
        "{text}"
    );
    assert!(text.contains("return /*?*/ 0x4000;"), "{text}");
    let returned = after
        .decompilation
        .return_type
        .as_ref()
        .expect("classified");
    assert_eq!(returned.status, ReturnTypeStatus::Inferred);
    assert_eq!(returned.ty.as_deref(), Some("void"));
    // With a call site too: the callers' reads.
    answer.lifecycle_only = false;
    answer.calls = vec![0x5000];
    let after = decompile(
        &ir,
        &Callers {
            unread: Some(answer),
            documented: false,
        },
        profile::current(),
    );
    let text = after.decompilation.text();
    assert!(
        text.contains("// return type: inferred void (RAX, or its first double argument unchanged; no caller reads RAX, RDX or XMM0)"),
        "{text}"
    );
}

#[test]
fn without_an_answer_the_result_stays() {
    let ir = leftover();
    let before = decompile(
        &ir,
        &Callers {
            unread: None,
            documented: false,
        },
        profile::before_return_types(),
    );
    for source in [
        // No caller evidence.
        Callers {
            unread: None,
            documented: false,
        },
        // A documented prototype of the function itself.
        Callers {
            unread: unread(&[0x5000], &[]),
            documented: true,
        },
        // A jump to the entry from code that is not the function's own:
        // that code's caller may read the result.
        Callers {
            unread: unread(&[0x5000], &[0x9000]),
            documented: false,
        },
    ] {
        let after = decompile(&ir, &source, profile::current());
        let text = after.decompilation.text();
        if source.documented {
            // The prototype decides.
            assert!(text.contains("return 0x4000;"), "{text}");
            assert!(!text.contains("// return type:"), "{text}");
        } else {
            // What the code allows, and no callers' type.
            assert_eq!(text, before.decompilation.text());
            assert!(text.contains("return /*?*/ 0x4000;"), "{text}");
            assert!(
                text.contains(
                    "// return type: unknown (RAX, or its first double argument unchanged)\n"
                ),
                "{text}"
            );
        }
    }
    // A jump from the function's own code (a loop back to its entry) is
    // no other way in.
    let own = decompile(
        &ir,
        &Callers {
            unread: unread(&[0x5000], &[0x1001]),
            documented: false,
        },
        profile::current(),
    );
    let text = own.decompilation.text();
    assert!(
        text.contains(
            "// return type: inferred void (RAX, or its first double argument unchanged; no caller reads RAX, RDX or XMM0)\n/*?*/ uint64_t sub_"
        ),
        "{text}"
    );
}

#[test]
fn a_callee_result_no_caller_reads_leaves_the_call_as_a_statement() {
    // `return sub_7000();` under the layers before.
    let ir = straight_line(vec![
        instruction(
            0x1000,
            LiftStatus::Partial,
            vec![Effect::AbiCall {
                target: ControlTarget::Direct { address: 0x7000 },
                convention: CallConvention::SysvAmd64,
                link_address: None,
                go_evidence: None,
            }],
        ),
        instruction(
            0x1001,
            LiftStatus::Exact,
            vec![Effect::Return { stack_pop_bytes: 0 }],
        ),
    ]);
    let source = Callers {
        unread: unread(&[0x5000], &[]),
        documented: false,
    };
    let before = decompile(&ir, &source, profile::before_return_types());
    let after = decompile(&ir, &source, profile::current());
    check_citations("unread callee result", &after);
    let old = before.decompilation.text();
    let text = after.decompilation.text();
    assert!(old.contains("return sub_7000("), "{old}");
    assert!(
        text.contains(
            "// return type: inferred void (no caller reads RAX, RDX or XMM0)\n/*?*/ uint64_t sub_"
        ),
        "{text}"
    );
    assert!(text.contains("return /*?*/ sub_7000("), "{text}");
}

#[test]
fn a_float_a_caller_may_hand_on_keeps_the_result() {
    // The synthetic instructions are `nop`s: they write no floating-point
    // register, so a caller's return hands nothing of theirs on.
    let ir = leftover();
    let mut answer = unread(&[0x5000], &[]).unwrap();
    answer.float_handed_on = true;
    let source = Callers {
        unread: Some(answer.clone()),
        documented: false,
    };
    let after = decompile(&ir, &source, profile::current());
    let text = after.decompilation.text();
    assert!(text.contains("inferred void"), "{text}");
    // An instruction writing XMM0 could be making a floating-point result
    // such a caller returns: the callers say nothing.
    let mut floating = leftover();
    floating.blocks[0].instructions[0].bytes = "0f28c1".into();
    let after = decompile(&floating, &source, profile::current());
    let text = after.decompilation.text();
    assert!(text.contains("return /*?*/ 0x4000;"), "{text}");
    assert!(!text.contains("inferred void"), "{text}");
    // Without a caller that could, it does not matter.
    answer.float_handed_on = false;
    let source = Callers {
        unread: Some(answer),
        documented: false,
    };
    let after = decompile(&floating, &source, profile::current());
    let text = after.decompilation.text();
    assert!(text.contains("inferred void"), "{text}");
}

#[test]
fn the_return_types_layer_is_bit_36_over_array_types() {
    let before = profile::before_return_types();
    let now = profile::before_reloaded_selector();
    assert_eq!(now, profile::with_return_types(before));
    assert_eq!(profile::current(), profile::with_reloaded_selector(now));
    assert_eq!(now.id, before.id | (1 << 36));
    assert!(now.has_return_types() && !before.has_return_types());
    assert!(now.has_array_types() && now.has_callee_types());
    assert_eq!(profile::without_return_types(now), before);
    assert_eq!(profile::profile(now.id), Some(now));
    // The callee sources take the layer's own digest.
    assert_ne!(
        crate::decompile::callees::source_digest_for_profile(now.id),
        crate::decompile::callees::source_digest_for_profile(before.id)
    );
}

/// A path that leaves by a jump MSVC marks as a call in tail position reads
/// no more of the vector than a call; the cases of a bounded `switch` are
/// each followed; any other indirect jump may read it.
#[test]
fn a_vector_is_followed_through_a_switch_and_not_past_a_tail_jump() {
    let base = 0x1_4000_0000_u64;
    let layout = PeLayout {
        image_base: base,
        exception_directory: None,
        base_relocations: None,
        debug_directory: None,
        load_config: None,
    };
    let read = |after: &[u8], extra: &[(u64, &[u8])], pe: Option<&PeLayout>| {
        CallerIndex::scan(code(base + 0x1000, after, extra), &[], pe, base)
            .xmm0_vector_read(base + 0x1000 + CALLEE, 32)
    };
    // rex.W jmp rax; rex.W jmp [rax + 0x18]; rex.W jmp [rip + slot]: what
    // cl gives `p->f(p)`, a call through a table and one of an import.
    assert!(!read(&[0x48, 0xff, 0xe0], &[], Some(&layout)));
    assert!(!read(&[0x48, 0xff, 0x60, 0x18], &[], Some(&layout)));
    assert!(!read(&[0x48, 0xff, 0x25, 0, 1, 0, 0], &[], Some(&layout)));
    assert!(read(&[0xff, 0xe0], &[], Some(&layout)));
    assert!(read(&[0xff, 0x24, 0xc8], &[], Some(&layout)));
    // cmp eax, 1; ja over; cdqe; mov ecx, [rsi + rax*4 + 0x1080];
    // add rcx, rsi; jmp rcx; over: ret, then the two cases.
    let switch = |bound: u8, last: &[u8]| {
        let mut bytes = vec![0x83, 0xf8, bound, 0x77, 0x0e, 0x48, 0x98];
        bytes.extend([0x8b, 0x8c, 0x86, 0x80, 0x10, 0, 0]);
        bytes.extend([0x48, 0x01, 0xf1, 0xff, 0xe1, 0xc3]);
        // movss [rdx], xmm0; ret
        bytes.extend([0xf3, 0x0f, 0x11, 0x02, 0xc3]);
        bytes.extend(last);
        bytes.push(0xc3);
        bytes
    };
    let first = 0x1000 + 5 + 20u32;
    let table: Vec<u8> = [first, first + 5]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    let extra: &[(u64, &[u8])] = &[(0x80, &table)];
    // movss [rdx], xmm0 or movups [rdx], xmm0 in the last case.
    let scalar = switch(1, &[0xf3, 0x0f, 0x11, 0x02]);
    let vector = switch(1, &[0x0f, 0x11, 0x02]);
    assert!(!read(&scalar, extra, Some(&layout)));
    assert!(read(&vector, extra, Some(&layout)));
    // Not relative to an image base, or a table shorter than the bound.
    assert!(read(&scalar, extra, None));
    let longer = switch(9, &[0xf3, 0x0f, 0x11, 0x02]);
    assert!(read(&longer, extra, Some(&layout)));
}

/// g++ jumps through memory and through a register where the target is a
/// label of the function too, and its case may store the whole vector:
/// `goto *p->next`, `goto *state` of a static variable, a `switch`, and a
/// `switch` in a function that never returns.
#[test]
fn a_computed_goto_or_a_switch_of_gcc_may_read_the_vector() {
    let read = |after: &[u8]| {
        CallerIndex::scan(code(0x1000, after, &[]), &[], None, 0)
            .xmm0_vector_read(0x1000 + CALLEE, 32)
    };
    // jmp [rbx + 8]; movss [rbp], xmm0; ret; movups [rbp], xmm0; ret
    assert!(read(&[
        0xff, 0x63, 0x08, 0xf3, 0x0f, 0x11, 0x45, 0, 0xc3, 0x0f, 0x11, 0x45, 0, 0xc3,
    ]));
    // jmp [rip + state]
    assert!(read(&[0xff, 0x25, 0, 1, 0, 0]));
    // cmp ebx, 5; ja over; lea rdx, [rip + table]; movsxd rax, [rdx + rbx*4];
    // add rax, rdx; notrack jmp rax; over: ret
    let table = [
        0x48, 0x8d, 0x15, 0, 1, 0, 0, 0x48, 0x63, 0x04, 0x9a, 0x48, 0x01, 0xd0, 0x3e, 0xff, 0xe0,
    ];
    let mut switch = vec![0x83, 0xfb, 5, 0x77, table.len() as u8];
    switch.extend(table);
    switch.push(0xc3);
    assert!(read(&switch));
    // The same without a bound: no other case is possible, no case returns.
    assert!(read(&table));
}

/// The upper lanes of the vector in XMM0 are read where a lane that came
/// from one of them reaches a store, a scalar operation or an instruction
/// whose lanes are not followed; not where a scalar is masked, spread or
/// widened with an instruction that works on the whole register.
#[test]
fn a_vector_is_read_where_one_of_its_upper_lanes_arrives() {
    let read = |after: &[&[u8]], lane_bits: u16| {
        let mut bytes = after.concat();
        bytes.push(0xc3);
        CallerIndex::scan(code(0x1000, &bytes, &[]), &[], None, 0)
            .xmm0_vector_read(0x1000 + CALLEE, lane_bits)
    };
    // xorps xmm0, [rip]; andps xmm0, [rip]
    let negate: &[u8] = &[0x0f, 0x57, 0x05, 0, 0, 0, 0];
    let magnitude: &[u8] = &[0x0f, 0x54, 0x05, 0, 0, 0, 0];
    // movss, movsd, movq, movups [rcx], xmm0
    let store_float: &[u8] = &[0xf3, 0x0f, 0x11, 0x01];
    let store_double: &[u8] = &[0xf2, 0x0f, 0x11, 0x01];
    let store_eight: &[u8] = &[0x66, 0x0f, 0xd6, 0x01];
    let store_vector: &[u8] = &[0x0f, 0x11, 0x01];
    assert!(!read(&[negate, store_float], 32));
    assert!(!read(&[magnitude, store_double], 64));
    assert!(read(&[negate, store_vector], 32));
    assert!(read(&[negate, store_vector], 64));
    // The second lane is part of a double.
    assert!(read(&[store_double], 32));
    assert!(read(&[store_eight], 32));
    assert!(!read(&[store_eight], 64));
    // movaps xmm1, xmm0; shufps xmm1, xmm1, imm; movups or movss [rcx], xmm1
    let copy: &[u8] = &[0x0f, 0x28, 0xc8];
    let spread: &[u8] = &[0x0f, 0xc6, 0xc9, 0x00];
    let second: &[u8] = &[0x0f, 0xc6, 0xc9, 0x55];
    assert!(!read(&[copy, spread, &[0x0f, 0x11, 0x09]], 32));
    assert!(read(&[copy, second, &[0xf3, 0x0f, 0x11, 0x09]], 32));
    // The second lane that is not read again says nothing.
    assert!(!read(&[copy, second], 32));
    // [unpcklps xmm0, xmm0;] cvtps2pd xmm0, xmm0; movsd: a float widened.
    let widen: &[u8] = &[0x0f, 0x5a, 0xc0];
    assert!(!read(&[widen, store_double], 32));
    assert!(!read(&[&[0x0f, 0x14, 0xc0], widen, store_vector], 32));
    assert!(read(&[widen, store_vector], 32));
    // movhlps xmm1, xmm0; movshdup xmm1, xmm0: upper lanes moved down by
    // instructions that are not followed.
    assert!(read(&[&[0x0f, 0x12, 0xc8]], 32));
    assert!(read(&[&[0xf3, 0x0f, 0x16, 0xc8]], 32));
    // mulss xmm0, xmm0; cvtsi2ss xmm1, eax; mulss xmm1, xmm0
    assert!(!read(
        &[
            &[0xf3, 0x0f, 0x59, 0xc0],
            &[0xf3, 0x0f, 0x2a, 0xc8],
            &[0xf3, 0x0f, 0x59, 0xc8]
        ],
        32
    ));
    // haddps xmm0, xmm0: the sum of two lanes.
    assert!(read(&[&[0xf2, 0x0f, 0x7c, 0xc0], store_float], 32));
}

/// A caller is proven to use the low lane alone where nothing of the lanes
/// above it is left in a register other code may read when it gets to run:
/// a callee, the caller's own caller, what a tail jump goes to.
#[test]
fn a_caller_that_may_hand_the_upper_lanes_on_is_no_proof_of_a_scalar() {
    let scan = |after: &[&[u8]], extra: &[(u64, &[u8])]| {
        CallerIndex::scan(code(0x1000, &after.concat(), extra), &[], None, 0)
    };
    let possible = |after: &[&[u8]]| scan(after, &[]).xmm0_vector_possible(0x1000 + CALLEE, 32);
    let ret: &[u8] = &[0xc3];
    // movss [rcx], xmm0; movss xmm0, [rdx]; movaps xmm7, xmm0; movaps xmm8, xmm0
    let store: &[u8] = &[0xf3, 0x0f, 0x11, 0x01];
    let load: &[u8] = &[0xf3, 0x0f, 0x10, 0x02];
    let to_seventh: &[u8] = &[0x0f, 0x28, 0xf8];
    let to_eighth: &[u8] = &[0x44, 0x0f, 0x28, 0xc0];
    // call to the int3 after it; jmp rax with a REX.W prefix; mulss xmm0, xmm0
    let call: &[u8] = &[0xe8, 0, 0, 0, 0];
    let tail: &[u8] = &[0x48, 0xff, 0xe0];
    let square: &[u8] = &[0xf3, 0x0f, 0x59, 0xc0];
    assert!(!possible(&[store, load, ret]));
    assert!(!possible(&[store, load, call, ret]));
    assert!(!possible(&[to_eighth, load, call, ret]));
    // Returned, also after scalar arithmetic, which leaves them.
    assert!(possible(&[ret]));
    assert!(possible(&[square, store, ret]));
    // Over a call, in XMM0 and where System V passes an argument.
    assert!(possible(&[store, call, load, ret]));
    assert!(possible(&[to_seventh, load, call, ret]));
    assert!(possible(&[store, tail]));
    // shufps xmm0, xmm0, 0 spreads the low lane, 0xaa the third.
    assert!(!possible(&[&[0x0f, 0xc6, 0xc0, 0], ret]));
    assert!(possible(&[&[0x0f, 0xc6, 0xc0, 0xaa], ret]));
    // The other question: only a lane read in sight.
    assert!(!scan(&[store, call, load, ret], &[]).xmm0_vector_read(0x1000 + CALLEE, 32));
    // No caller at all, and a jump to the entry.
    assert!(!scan(&[ret], &[]).xmm0_vector_possible(0x9000, 32));
    let to = |from: u64| (0x1000 + CALLEE).wrapping_sub(from + 5) as u32;
    let mut jump = vec![0xe9];
    jump.extend(to(0x1140).to_le_bytes());
    assert!(scan(&[store, load, ret], &[(0x140, &jump)]).xmm0_vector_possible(0x1000 + CALLEE, 32));
}

/// Every kind of caller of a function code outside the image may reach as
/// well: its address is taken.
#[test]
fn a_direct_call_that_reads_the_result_is_found_beside_other_ways_in() {
    let reads = |after: &[u8], extra: &[(u64, &[u8])], entry: u64| {
        CallerIndex::scan(code(0x1000, after, extra), &[], None, 0).direct_reads(0x1000 + entry)
    };
    let (ret, zero, copy): (&[u8], &[u8], &[u8]) =
        (&[0xc3], &[0x31, 0xc0, 0xc3], &[0x89, 0xc1, 0xc3]);
    // xor eax, eax; ret, and ret: overwritten, or handed on.
    assert_eq!(reads(zero, &[], CALLEE), DirectReads::Unread);
    assert_eq!(reads(ret, &[], CALLEE), DirectReads::HandedOn);
    // mov ecx, eax; cvttss2si eax, xmm0.
    assert_eq!(reads(copy, &[], CALLEE), DirectReads::Read);
    assert_eq!(
        reads(&[0xf3, 0x0f, 0x2c, 0xc0, 0xc3], &[], CALLEE),
        DirectReads::Read
    );
    assert_eq!(reads(zero, &[], 0x180), DirectReads::NoCall);
    // jmp rcx after the call.
    assert_eq!(reads(&[0xff, 0xe1], &[], CALLEE), DirectReads::Unknown);
    // A second call that reads it, and one through a jump to the entry.
    let second = call(0x40, CALLEE);
    let thunk = call(0x40, 0x60);
    let mut jump = call(0x60, CALLEE);
    jump[0] = 0xe9;
    for extra in [
        &[(0x40, &second[..]), (0x45, copy)][..],
        &[(0x40, &thunk[..]), (0x45, copy), (0x60, &jump[..])],
    ] {
        assert_eq!(reads(zero, extra, CALLEE), DirectReads::Read);
    }
}

/// Instructions that name a result register and take nothing from it, each
/// beside one that reads it.
#[test]
fn a_register_filled_whatever_it_held_is_no_read() {
    let ends = |start: &[u8]| answer(&[start, &[0x31, 0xc0, 0xc3]].concat(), &[]).is_some();
    // pcmpeqd xmm0, xmm0 (all ones); movups [rbx], xmm0.
    assert!(ends(&[0x66, 0x0f, 0x76, 0xc0, 0x0f, 0x11, 0x03]));
    // pcmpeqd xmm0, xmm1.
    assert!(!ends(&[0x66, 0x0f, 0x76, 0xc1]));
    // or eax, -1; or eax, 1; and eax, 0.
    assert!(ends(&[0x83, 0xc8, 0xff]));
    assert!(!ends(&[0x83, 0xc8, 0x01]));
    assert!(ends(&[0x83, 0xe0, 0x00]));
    // vzeroupper.
    assert!(ends(&[0xc5, 0xf8, 0x77]));
    // mov al, 1; mov [rbx], al, and mov [rbx], eax: the upper bits.
    assert!(ends(&[0xb0, 0x01, 0x88, 0x03]));
    assert!(!ends(&[0xb0, 0x01, 0x89, 0x03]));
    // int 0x29 ends the process; int 0x2e is a system call.
    assert!(answer(&[0xcd, 0x29], &[]).is_some());
    assert_eq!(answer(&[0xcd, 0x2e, 0x31, 0xc0, 0xc3], &[]), None);
}

/// `fprem` divides ST0 by ST1: both the caller's own after two `fld1`, the
/// second one the function's after one.
#[test]
fn values_pushed_after_the_call_lie_above_the_result() {
    let fprem = [0xd9, 0xf8, 0x31, 0xc0, 0xc3];
    let own = [&[0xd9, 0xe8, 0xd9, 0xe8][..], &fprem].concat();
    assert!(answer(&own, &[]).is_some());
    let mixed = [&[0xd9, 0xe8][..], &fprem].concat();
    assert_eq!(answer(&mixed, &[]), None);
    // fld1; fstp [rbx]; fstp [rbx]: the second stores the function's.
    let popped = [0xd9, 0xe8, 0xdd, 0x1b, 0xdd, 0x1b, 0x31, 0xc0, 0xc3];
    assert_eq!(answer(&popped, &[]), None);
}

/// `g(f(x))`: XMM0 stays as `f` left it and `g` reads it.
#[test]
fn a_number_the_next_callee_reads_is_passed_on() {
    let passed = |set: &[u8], callee: &[u8]| {
        let next = 0x1005 + set.len() as u64;
        let after = [set, &call(next, 0x1180), &[0x31, 0xc0, 0xc3]].concat();
        let answer = answer(&after, &[(0x180, callee)]).expect("an answer");
        let code = code(0x1000, &after, &[(0x180, callee)]);
        let reads = CallerIndex::scan(code, &[], None, 0).direct_reads(0x1000 + CALLEE);
        let taken = reads == DirectReads::Read;
        assert_eq!(taken, !answer.float_passed.is_empty());
        (answer.float_passed, answer.float_width.bits())
    };
    // movss/movsd [rcx], xmm0; xor eax, eax; ret.
    let float = [0xf3, 0x0f, 0x11, 0x01, 0x31, 0xc0, 0xc3];
    let double = [0xf2, 0x0f, 0x11, 0x01, 0x31, 0xc0, 0xc3];
    assert_eq!(passed(&[], &float), (vec![0x1000], Some(32)));
    assert_eq!(passed(&[], &double), (vec![0x1000], Some(64)));
    // xorps xmm0, xmm0 in the caller, and in the callee.
    assert_eq!(passed(&[0x0f, 0x57, 0xc0], &float), (Vec::new(), None));
    let cleared = [&[0x0f, 0x57, 0xc0][..], &float].concat();
    assert_eq!(passed(&[], &cleared), (Vec::new(), None));
    // A function that takes `...`: test al, al; je +5; movaps [rsp-24], xmm0;
    // xor eax, eax; ret. With AL = 0 it reads no number.
    let variadic = [
        0x84, 0xc0, 0x74, 0x05, 0x0f, 0x29, 0x44, 0x24, 0xe8, 0x31, 0xc0, 0xc3,
    ];
    assert_eq!(passed(&[0x31, 0xc0], &variadic), (Vec::new(), None));
    assert_eq!(passed(&[0xb8, 1, 0, 0, 0], &variadic), (vec![0x1000], None));
}

/// Which register is read, and how wide.
#[test]
fn the_reads_of_a_number_tell_its_width() {
    let reads = |after: &[u8]| {
        let after = [after, &[0x31, 0xc0, 0xc3]].concat();
        let index = CallerIndex::scan(code(0x1000, &after, &[]), &[], None, 0);
        let answer = index.result_use(0x1000 + CALLEE).expect("an answer");
        let width = answer.float_width.bits();
        (answer.reads.expect("the reads"), width)
    };
    // movss [rbx], xmm0; movsd [rbx], xmm0; movq [rbx], xmm0, which may be
    // two floats; movaps xmm2, xmm0; movsd [rbx], xmm2.
    for (after, width) in [
        (&[0xf3, 0x0f, 0x11, 0x03][..], Some(32)),
        (&[0xf2, 0x0f, 0x11, 0x03], Some(64)),
        (&[0x66, 0x0f, 0xd6, 0x03], None),
        (&[0x0f, 0x28, 0xd0, 0xf2, 0x0f, 0x11, 0x13], Some(64)),
    ] {
        let (reads, found) = reads(after);
        assert_eq!((&reads.float[..], found), (&[0x1000][..], width));
        assert!(reads.beside.is_empty() && reads.integer.is_empty());
    }
    // movss [rbx], xmm1: a second register alone.
    let (second, width) = reads(&[0xf3, 0x0f, 0x11, 0x0b]);
    assert_eq!((&second.beside[..], width), (&[0x1000][..], None));
    assert!(second.float.is_empty());
    // push rdx; push rax.
    assert!(reads(&[0x52]).0.rdx_alone());
    assert!(!reads(&[0x50]).0.rdx_alone());
}
