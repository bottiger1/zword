# A function whose unlikely path is a part of its own, placed in another
# section and described by an FDE that starts in the function's frame, as
# a compiler's cold-path splitting leaves it. The function jumps into the
# part and the part jumps back.
        .intel_syntax noprefix
        .text
        .globl  check_range
        .type   check_range, @function
check_range:
        .cfi_startproc
        push    rbp
        .cfi_def_cfa_offset 16
        .cfi_offset rbp, -16
        mov     rbp, rsp
        .cfi_def_cfa_register rbp
        test    edi, edi
        js      check_range.cold
        lea     eax, [rdi + rdi]
.Lback:
        pop     rbp
        .cfi_def_cfa rsp, 8
        ret
        .cfi_endproc
        .size   check_range, .-check_range

        .section .text.unlikely, "ax", @progbits
check_range.cold:
        .cfi_startproc
        .cfi_def_cfa rbp, 16
        .cfi_offset rbp, -16
        mov     eax, -1
        jmp     .Lback
        .cfi_endproc
