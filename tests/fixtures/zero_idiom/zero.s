# Synthetic names only, nothing from the reference images.
# `fill` zeroes R10D on six paths none of which dominates another and stores
# it, so the text reads the zeroing as `xor r10d, r10d` six times: once
# more than value numbering keeps candidates for. The seventh path stores
# AL ^ AH, two parts of one register that are not equal.
    .intel_syntax noprefix
    .text

    .globl fill
fill:                          # fill(int which, int *out, ..., long r9)
    cmp ecx, 1
    je one
    cmp ecx, 2
    je two
    cmp ecx, 3
    je three
    cmp ecx, 4
    je four
    cmp ecx, 5
    je five
    cmp ecx, 6
    je six
    mov rax, r9
    xor al, ah
    mov byte ptr [rdx+0x40], al
    ret
one:
    xor r10d, r10d
    mov dword ptr [rdx+4], r10d
    ret
two:
    xor r10d, r10d
    mov dword ptr [rdx+8], r10d
    ret
three:
    xor r10d, r10d
    mov dword ptr [rdx+12], r10d
    ret
four:
    xor r10d, r10d
    mov dword ptr [rdx+16], r10d
    ret
five:
    xor r10d, r10d
    mov dword ptr [rdx+20], r10d
    ret
six:
    xor r10d, r10d
    mov dword ptr [rdx+24], r10d
    ret

    .section .drectve
    .ascii " -export:fill"
