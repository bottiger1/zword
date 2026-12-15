# Synthetic names only, nothing from the reference images.
# System V: a partial write over RAX before a return, the same after a
# variadic prologue's test of AL, AL written for a variadic call, and the
# entry RAX or R11 read through a mask alone, two masks of RAX combined,
# and a merge over RAX made by a mask and an or that a call reads.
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

    .globl mask_only
    .type mask_only, @function
mask_only:                     # the entry AL through a 64-bit mask, returned
    and rax, 0xff
    ret
    .size mask_only, . - mask_only

    .globl mask_index
    .type mask_index, @function
mask_index:                    # the entry AL masked and used as an index
    and rax, 0xff
    lea rax, [rdi + rax*8]
    ret
    .size mask_index, . - mask_index

    .globl mask_r11
    .type mask_r11, @function
mask_r11:                      # R11 masked and used as an index
    and r11, 0xf
    mov rax, qword ptr [rdi + r11*8]
    ret
    .size mask_r11, . - mask_r11

    .globl two_masks
    .type two_masks, @function
two_masks:                     # two masks of the entry RAX combined, stored
    mov rcx, rax
    and rax, -256
    and rcx, -65536
    or rax, rcx
    mov qword ptr [rdi], rax
    ret
    .size two_masks, . - two_masks

    .globl passed_merge
    .type passed_merge, @function
passed_merge:                  # a merge over RAX built by mask and or, then a call
    push rbx
    and rax, -256
    or rax, 1
    call emit_line@PLT
    pop rbx
    ret
    .size passed_merge, . - passed_merge

    .globl tail_merge
    .type tail_merge, @function
tail_merge:                    # the same, then a tail call
    and rax, -256
    or rax, 1
    jmp emit_line@PLT
    .size tail_merge, . - tail_merge

    .section .note.GNU-stack,"",@progbits
