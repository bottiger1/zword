use crate::decompile::x87_remainder::tests::{graph, run_graph};

const RET: &[u8] = &[0xc3];
/// `mov dword ptr [rdi+4], 1`
const STORE: &[u8] = &[0xc7, 0x47, 0x04, 1, 0, 0, 0];

/// `void f(T *p)` of one block: `code`, then the store.
fn text(code: &[&[u8]]) -> String {
    let mut block = code.to_vec();
    block.extend([STORE, RET]);
    run_graph(&graph(&[(&block, &[])])).text()
}

/// Every form a compiler loads a register in, its value then lost.
#[test]
fn a_load_into_a_register_nothing_reads_is_a_statement() {
    /// `xor eax, eax`, so that no load can be the result.
    const ZERO: &[u8] = &[0x31, 0xc0];
    for (code, read) in [
        // mov eax, [rdi+8]
        (&[0x8b, 0x47, 0x08][..], "*(uint32_t*)(rdi + 8)"),
        // mov rax, [rdi+8]
        (&[0x48, 0x8b, 0x47, 0x08], "*(uint64_t*)(rdi + 8)"),
        // movzx eax, byte ptr [rdi+8]
        (&[0x0f, 0xb6, 0x47, 0x08], "*(uint8_t*)(rdi + 8)"),
        // movsx eax, word ptr [rdi+8]
        (&[0x0f, 0xbf, 0x47, 0x08], "*(uint16_t*)(rdi + 8)"),
        // mov al, [rdi+8]
        (&[0x8a, 0x47, 0x08], "*(uint8_t*)(rdi + 8)"),
    ] {
        let text = text(&[code, ZERO]);
        assert_eq!(text.matches(read).count(), 1, "{read}\n{text}");
    }
}

/// A vector register may hold an argument, which no call of this form
/// names, or the result.
#[test]
fn a_vector_register_a_call_may_take_is_no_unread_load() {
    // movsd xmm0, [rdi+8]; ret: the result.
    let text = run_graph(&graph(&[(&[&[0xf2, 0x0f, 0x10, 0x47, 0x08], RET], &[])])).text();
    assert!(!text.contains("v1 = "), "{text}");
}

/// A restored register, a word popped to move the stack pointer and an
/// instruction that computes with memory and keeps no result (a runtime's
/// null check) are no reads the source makes.
#[test]
fn a_load_of_the_frame_or_for_the_flags_is_no_statement() {
    for code in [
        // push rbx; pop rcx
        &[&[0x53][..], &[0x59]][..],
        // sub rsp, 24; mov rbx, [rsp+8]; add rsp, 24
        &[
            &[0x48, 0x83, 0xec, 0x18],
            &[0x48, 0x8b, 0x5c, 0x24, 0x08],
            &[0x48, 0x83, 0xc4, 0x18],
        ],
        // test byte ptr [rdi+8], al
        &[&[0x84, 0x47, 0x08]],
    ] {
        let text = text(code);
        assert!(!text.contains(" + 8)"), "{text}");
        assert!(!text.contains("v1 = "), "{text}");
    }
}
