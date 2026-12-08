# A stand-in for a statically linked unwinder entry: hidden, so the calls
# bind to it directly and a stripped image keeps no name for it. Like the
# real routine it never returns to its caller; it ends by installing a
# context (here: a stack pointer and an address read from its argument).
    .text
    .globl _Unwind_Resume
    .hidden _Unwind_Resume
    .type _Unwind_Resume,@function
    .p2align 4
_Unwind_Resume:
    .cfi_startproc
    movq (%rdi), %rax
    movq 8(%rdi), %rsp
    jmpq *%rax
    .cfi_endproc
    .size _Unwind_Resume, .-_Unwind_Resume
