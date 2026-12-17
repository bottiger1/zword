/* Three switches whose rare case lies in a cold part that only the jump
 * table enters (sj_cold, sj_cold2, sj_cold3). sj_disp and sj_disp3 check
 * the index against the table's size first; sj_disp2 does not, so nothing
 * proves where its table ends. Before them, sj_san starts as a sanitizer
 * writes a function: a jump over six bytes of data, whose first two read
 * as a jump into sj_cold. Last, sj_mid enters its cold part sj_cold4 in
 * the middle, where code jumps back to the part's start. EDIT changes only
 * the four cold blocks.
 * Built by build.sh; see README.md. */
#ifdef EDIT
#define K 9
#define K2 13
#define K3 19
#define K4 23
#else
#define K 7
#define K2 11
#define K3 17
#define K4 21
#endif
        .text
        .globl sj_san
        .type sj_san, @function
        .p2align 4
sj_san:
        .cfi_startproc
        .byte 0xeb, 0x06
        /* Data: 0x76 and the distance to sj_cold (jbe, read as code),
         * then four bytes that read as one instruction. */
        .byte 0x76
        .byte sj_cold + 2 - (. + 1)
        .byte 0x0f, 0x1f, 0x40, 0x00
        lea 1(%rdi), %eax
        ret
        .cfi_endproc
        .size sj_san, .-sj_san

        .type sj_cold, @function
sj_cold:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        nop
        nop
        imul $K, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_cold, .-sj_cold

        .globl sj_disp
        .type sj_disp, @function
        .p2align 4
sj_disp:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        mov %esi, %ebx
        xor %eax, %eax
        cmp $3, %edi
        ja .Lout
        mov %edi, %edi
        lea .Ltable(%rip), %rdx
        movslq (%rdx,%rdi,4), %rax
        add %rdx, %rax
        jmp *%rax
.Lc0:
        lea 1(%rbx), %eax
        jmp .Lout
.Lc1:
        lea 2(%rbx), %eax
        jmp .Lout
.Lc3:
        lea 3(%rbx), %eax
.Lout:
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_disp, .-sj_disp

        .globl sj_disp2
        .type sj_disp2, @function
        .p2align 4
sj_disp2:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        mov %esi, %ebx
        mov %edi, %edi
        lea .Ltable2(%rip), %rdx
        movslq (%rdx,%rdi,4), %rax
        add %rdx, %rax
        jmp *%rax
.Ld0:
        lea 5(%rbx), %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_disp2, .-sj_disp2

        .type sj_cold2, @function
sj_cold2:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        imul $K2, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_cold2, .-sj_cold2

        .globl sj_disp3
        .type sj_disp3, @function
        .p2align 4
sj_disp3:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        mov %esi, %ebx
        xor %eax, %eax
        cmp $1, %edi
        ja .Lout3
        mov %edi, %edi
        lea .Ltable3(%rip), %rdx
        movslq (%rdx,%rdi,4), %rax
        add %rdx, %rax
        jmp *%rax
.Le0:
        lea 7(%rbx), %eax
.Lout3:
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_disp3, .-sj_disp3

        .type sj_cold3, @function
sj_cold3:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        imul $K3, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_cold3, .-sj_cold3

        .globl sj_mid
        .type sj_mid, @function
        .p2align 4
sj_mid:
        .cfi_startproc
        push %rbx
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        mov %edi, %ebx
        test %edi, %edi
        js .Lmid4
        lea 3(%rbx), %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_mid, .-sj_mid

        .type sj_cold4, @function
sj_cold4:
        .cfi_startproc
        .cfi_def_cfa_offset 16
        .cfi_offset %rbx, -16
        imul $K4, %ebx, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_def_cfa_offset 16
.Lmid4:
        cmp $-5, %ebx
        jl sj_cold4
        mov $-1, %eax
        pop %rbx
        .cfi_def_cfa_offset 8
        ret
        .cfi_endproc
        .size sj_cold4, .-sj_cold4

        .section .rodata
        .p2align 2
.Ltable:
        .long .Lc0 - .Ltable
        .long .Lc1 - .Ltable
        .long sj_cold - .Ltable
        .long .Lc3 - .Ltable
.Ltable2:
        .long .Ld0 - .Ltable2
        .long sj_cold2 - .Ltable2
.Ltable3:
        .long .Le0 - .Ltable3
        .long sj_cold3 - .Ltable3
        .section .note.GNU-stack,"",@progbits
