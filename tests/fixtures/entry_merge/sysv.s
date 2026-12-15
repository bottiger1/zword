# Synthetic names only, nothing from the reference images.
# System V: a partial write over RAX before a return, the same after a
# variadic prologue's test of AL, and AL written for a variadic call.
    .intel_syntax noprefix
    .text

    .globl ready
    .type ready, @function
ready:                         # writes AL only, returns RAX
    mov al, 1
    ret
    .size ready, . - ready

    .globl gather
    .type gather, @function
gather:                        # variadic: tests AL, saves XMM0, writes AL
    sub rsp, 0x18
    test al, al
    je gather_saved
    movaps xmmword ptr [rsp], xmm0
gather_saved:
    mov al, 1
    add rsp, 0x18
    ret
    .size gather, . - gather

    .globl report
    .type report, @function
report:                        # AL set for a variadic call it makes
    push rbx
    mov al, 2
    call emit_line@PLT
    pop rbx
    ret
    .size report, . - report

    .section .note.GNU-stack,"",@progbits
