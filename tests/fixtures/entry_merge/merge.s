# Synthetic names only, nothing from the reference images.
# Microsoft x64: partial writes over registers whose entry value the
# convention gives no meaning (RAX, R11), and the same writes over an
# argument register, a callee-saved one and a whole read of RAX.
    .intel_syntax noprefix
    .text

    .globl is_five
is_five:                       # sets AL only, returns RAX
    cmp ecx, 5
    sete al
    ret

    .globl one
one:                           # writes AL only, returns RAX
    mov al, 1
    ret

    .globl pick
pick:                          # writes AL on two paths, returns RAX
    test ecx, ecx
    je pick_two
    mov al, 1
    ret
pick_two:
    mov al, 2
    ret

    .globl low_byte
low_byte:                      # stores R11 after writing R11B
    mov r11b, cl
    mov qword ptr [rdx], r11
    ret

    .globl arg_merge
arg_merge:                     # stores RCX, a parameter, after writing CL
    mov cl, 1
    mov qword ptr [rdx], rcx
    ret

    .globl saved_merge
saved_merge:                   # stores RBX after writing BL, restores RBX
    push rbx
    mov bl, 1
    mov qword ptr [rdx], rbx
    pop rbx
    ret

    .globl whole
whole:                         # stores RAX as it was entered with
    mov qword ptr [rcx], rax
    ret

    .section .drectve
    .ascii " -export:is_five -export:one -export:pick -export:low_byte"
    .ascii " -export:arg_merge -export:saved_merge -export:whole"
