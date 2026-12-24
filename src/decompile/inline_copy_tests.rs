use crate::decompile::x87_remainder::tests::{graph, run_graph};

/// The statement of `code`, then `ret`, that names its `rep movs`.
fn statement(code: &[&[u8]]) -> String {
    let mut block = code.to_vec();
    block.push(&[0xc3]);
    let text = run_graph(&graph(&[(&block, &[])])).text();
    text.lines()
        .find(|line| line.contains("inline: rep movs"))
        .unwrap_or_else(|| panic!("{text}"))
        .trim()
        .to_owned()
}

const REP_MOVSB: &[u8] = &[0xf3, 0xa4];
const REP_MOVSW: &[u8] = &[0x66, 0xf3, 0xa5];
const REP_MOVSD: &[u8] = &[0xf3, 0xa5];
const REP_MOVSQ: &[u8] = &[0xf3, 0x48, 0xa5];
/// `mov rcx, rdx`
const COUNT: &[u8] = &[0x48, 0x89, 0xd1];
/// `mov rsi, rdi`
const SAME: &[u8] = &[0x48, 0x89, 0xfe];

/// `add rdi, by`
const fn up(by: u8) -> [u8; 4] {
    [0x48, 0x83, 0xc7, by]
}

/// `mov ecx, count`
const fn elements(count: u8) -> [u8; 5] {
    [0xb9, count, 0, 0, 0]
}

/// What the instruction does with ranges that overlap (Intel SDM, "MOVS"):
/// each element read sees the ones written before it. `memcpy` has no
/// meaning there, and `memmove` keeps the source as it was.
#[test]
fn a_copy_into_its_own_source_is_the_instruction() {
    for (code, call) in [
        // `for (i = 0; i < n; i++) p[i + 1] = p[i]` of 16-byte elements.
        (
            [SAME, &up(0x10), COUNT, REP_MOVSQ],
            "__movsq(rdi + 0x10, rdi, rdx);",
        ),
        (
            [SAME, &up(1), COUNT, REP_MOVSB],
            "__movsb(rdi + 1, rdi, rdx);",
        ),
        (
            [SAME, &up(2), COUNT, REP_MOVSW],
            "__movsw(rdi + 2, rdi, rdx);",
        ),
        // One element more than the distance holds.
        (
            [SAME, &up(0x10), &elements(5), REP_MOVSD],
            "__movsd(rdi + 0x10, rdi, 5);",
        ),
    ] {
        let line = statement(&code);
        assert!(line.starts_with(call), "{line}");
        assert!(line.contains("the ranges overlap past "), "{line}");
    }
}

#[test]
fn ranges_a_known_distance_apart_are_memcpy_and_a_copy_down_is_memmove() {
    // Exactly as many bytes as the distance.
    let line = statement(&[SAME, &up(0x10), &elements(4), REP_MOVSD]);
    assert_eq!(
        line,
        "memcpy(rdi + 0x10, rdi, 0x10); /* inline: rep movsd */"
    );
    // mov ecx, edx; and ecx, 7: at most seven bytes, eight bytes up. One bit
    // more in the mask and nine bytes may be copied.
    for (mask, call) in [(7, "memcpy("), (8, "memcpy("), (9, "__movsb(")] {
        let line = statement(&[&[0x89, 0xd1], &[0x83, 0xe1, mask], SAME, &up(8), REP_MOVSB]);
        assert!(line.starts_with(call), "{mask}: {line}");
    }
    // lea rsi, [rdi+8]: down by one element, any count.
    let line = statement(&[&[0x48, 0x8d, 0x77, 8], COUNT, REP_MOVSQ]);
    assert_eq!(
        line,
        "memmove(rdi, rdi + 8, rdx * 8); /* inline: rep movsq */"
    );
    // The same distance, one element.
    let line = statement(&[&[0x48, 0x8d, 0x77, 8], &elements(1), REP_MOVSQ]);
    assert_eq!(line, "memcpy(rdi, rdi + 8, 8); /* inline: rep movsq */");
}

#[test]
fn ranges_a_variable_distance_apart_may_overlap() {
    // An LZ match: mov rsi, rdi; sub rsi, r8; rep movsb
    let line = statement(&[SAME, &[0x4c, 0x29, 0xc6], COUNT, REP_MOVSB]);
    assert_eq!(
        line,
        "__movsb(rdi, rdi - r8, rdx); /* inline: rep movsb, element by element: the ranges may \
         overlap */"
    );
    // Two unrelated pointers: what a compiler inlines for `memcpy`.
    let line = statement(&[COUNT, REP_MOVSB]);
    assert_eq!(line, "memcpy(rdi, rsi, rdx); /* inline: rep movsb */");
}

/// `p[i] = p[j]` of 64-byte structures: the same element or another one.
/// A copy longer than the element reaches the next one.
#[test]
fn elements_of_one_array_do_not_overlap() {
    // shl rdx, 6; shl r8, 6; lea rsi, [rdi+rdx]; add rdi, r8
    let addresses: &[&[u8]] = &[
        &[0x48, 0xc1, 0xe2, 6],
        &[0x49, 0xc1, 0xe0, 6],
        &[0x48, 0x8d, 0x34, 0x17],
        &[0x4c, 0x01, 0xc7],
    ];
    for (count, call) in [(8, "memcpy("), (9, "__movsq(")] {
        let mut code = addresses.to_vec();
        let count = elements(count);
        code.extend([&count[..], REP_MOVSQ]);
        let line = statement(&code);
        assert!(line.starts_with(call), "{line}");
    }
}
