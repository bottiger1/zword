/* A cold block (ch_late) entered only from another cold block
 * (ch_early), which ch_owner alone enters: both are parts of ch_owner.
 * ch_other holds, inside one instruction (a 64-bit immediate), the bytes
 * of a jump into ch_late; no instruction of it jumps there. EDIT changes
 * only ch_late. The jumps are written rel32, as a compiler writes a jump
 * to a part placed far away.
 * Built by build.sh; see README.md. */
#ifdef EDIT
#define K 9
#else
#define K 7
#endif
        .text
        .globl ch_owner
        .type ch_owner, @function
        .p2align 4
ch_owner:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        lea 5(%rdi), %ebx
        test %edi, %edi
        {disp32} js ch_early
        lea 4(%rbx), %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size ch_owner, .-ch_owner

        .globl ch_other
        .type ch_other, @function
        .p2align 4
ch_other:
        .cfi_startproc
        /* movabs $imm64, %rax: the immediate's fourth byte is 0xe9 and
         * its last four bytes are the distance from the instruction's end
         * to ch_late. */
        .byte 0x48, 0xb8, 0x11, 0x22, 0x33, 0xe9
        .long ch_late - (. + 4)
        add %rdi, %rax
        ret
        .cfi_endproc
        .size ch_other, .-ch_other

        .type ch_early, @function
ch_early:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        add $3, %ebx
        {disp32} jmp ch_late
        .cfi_endproc
        .size ch_early, .-ch_early

        .type ch_late, @function
ch_late:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        imul $K, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size ch_late, .-ch_late
        .section .note.GNU-stack,"",@progbits
