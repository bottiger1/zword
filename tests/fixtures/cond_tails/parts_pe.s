# Conditional jumps that leave a function's own range without leaving for
# another function, and one that does, for the cond_tails fixture. The
# unwind data is written by hand, as in MSVC output.
#
#   near_part   jumps with nothing allocated to near_part_more, a row
#               chained to its own: a part of the same function.
#   framed      jumps with its frame allocated to `target`.
#   shared      jumps with nothing allocated to code without a row of its
#               own after its row ends.
#   falls       jumps to `target` and also falls through into it.
#   leaves      jumps with nothing allocated to `target`, which has a row
#               of its own: a tail call when the condition holds.
        .intel_syntax noprefix
        .text
        .globl  main
        .p2align 4
main:
        sub     rsp, 40
        mov     ecx, 1
        call    near_part
        mov     ecx, eax
        call    framed
        mov     ecx, eax
        call    shared
        mov     ecx, eax
        call    falls
        mov     ecx, eax
        call    leaves
        add     rsp, 40
        ret
main_end:

        .p2align 4
near_part:
        test    ecx, ecx
        jne     near_part_more
        xor     eax, eax
        ret
near_part_end:

        .p2align 4
framed:
        push    rbx
        sub     rsp, 32
        mov     ebx, ecx
        test    ecx, ecx
        jne     target
        mov     eax, ebx
        add     rsp, 32
        pop     rbx
        ret
framed_end:

        .p2align 4
shared:
        test    ecx, ecx
        jne     .Lshared_tail
        xor     eax, eax
        ret
shared_end:
.Lshared_tail:
        lea     eax, [rcx + 1]
        ret

        .p2align 4
leaves:
        test    ecx, ecx
        jne     target
        mov     eax, 3
        ret
leaves_end:

        .p2align 4
falls:
        test    ecx, ecx
        jne     target
        mov     ecx, 5
falls_end:
target:
        push    rbx
        sub     rsp, 32
        lea     ebx, [rcx + 7]
        mov     eax, ebx
        add     rsp, 32
        pop     rbx
        ret
target_end:

near_part_more:
        lea     eax, [rcx + 2]
        ret
near_part_more_end:

        .section .xdata,"dr"
        .p2align 2
main_unwind:
        .byte   0x01, 0x04, 0x01, 0x00
        .byte   0x04, 0x42, 0x00, 0x00
        .p2align 2
leaf_unwind:
        .byte   0x01, 0x00, 0x00, 0x00
        .p2align 2
framed_unwind:
        .byte   0x01, 0x05, 0x02, 0x00
        .byte   0x05, 0x32, 0x01, 0x30
        .p2align 2
near_part_more_unwind:
        .byte   0x21, 0x00, 0x00, 0x00
        .rva    near_part
        .rva    near_part_end
        .rva    leaf_unwind

        .section .pdata,"dr"
        .p2align 2
        .rva    main, main_end, main_unwind
        .rva    near_part, near_part_end, leaf_unwind
        .rva    framed, framed_end, framed_unwind
        .rva    shared, shared_end, leaf_unwind
        .rva    leaves, leaves_end, leaf_unwind
        .rva    falls, falls_end, leaf_unwind
        .rva    target, target_end, framed_unwind
        .rva    near_part_more, near_part_more_end, near_part_more_unwind
