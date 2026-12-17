/* A cold block two functions enter, with an unwind entry of its own that
 * starts in the frame both set up (a push of rbx). It belongs to neither
 * alone: it stays a function of its own. And the same with one function
 * entering its block (tw_one, tw_one_cold): that block is its part. EDIT
 * changes only the two blocks. The jumps are written rel32, as a compiler
 * writes a jump to a part placed far away.
 * Built by build.sh; see README.md. */
#ifdef EDIT
#define K 9
#else
#define K 7
#endif
        .text
        .globl tw_two_a
        .type tw_two_a, @function
        .p2align 4
tw_two_a:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        mov %edi, %ebx
        test %edi, %edi
        {disp32} js tw_two_cold
        lea 1(%rbx), %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size tw_two_a, .-tw_two_a

        .globl tw_two_b
        .type tw_two_b, @function
        .p2align 4
tw_two_b:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        lea 3(%rdi), %ebx
        test %edi, %edi
        {disp32} js tw_two_cold
        lea 2(%rbx), %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size tw_two_b, .-tw_two_b

        .type tw_two_cold, @function
tw_two_cold:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        imul $K, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size tw_two_cold, .-tw_two_cold

        .globl tw_one
        .type tw_one, @function
        .p2align 4
tw_one:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        lea 5(%rdi), %ebx
        test %edi, %edi
        {disp32} js tw_one_cold
        lea 4(%rbx), %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size tw_one, .-tw_one

        .type tw_one_cold, @function
tw_one_cold:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        imul $K, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size tw_one_cold, .-tw_one_cold
        .section .note.GNU-stack,"",@progbits
