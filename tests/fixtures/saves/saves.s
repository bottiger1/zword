# Saves of preserved registers that are not read back, preserved registers
# left changed, and writes over the return address through addresses the
# stack pointer reaches only by a sum.
    .intel_syntax noprefix
    .text
    .macro FN name
    .globl \name
    .type \name,@function
    .p2align 4
\name:
    .endm

# `fp = __builtin_frame_address(0); fp[0] = x;` as clang emits it: the
# store over the saved RBP is what `pop rbp` restores.
FN over_save
    push rbp
    mov rbp, rsp
    mov rax, rdi
    mov qword ptr [rbp], rdi
    pop rbp
    ret

# The same with GCC's sequentially consistent fence after the store.
FN over_save_fence
    push rbp
    mov rbp, rsp
    mov rax, rdi
    mov qword ptr [rbp], rdi
    lock or qword ptr [rsp], 0
    pop rbp
    ret

# A save read back unchanged stays hidden.
FN kept_save
    push rbx
    mov ebx, edi
    lea eax, [rbx + 1]
    pop rbx
    ret

# RBP is left holding the argument.
FN clobber_rbp
    mov rbp, rdi
    mov eax, edi
    ret

# POP computes its rsp-based address after the increment: RDI lands on the
# return address.
FN pop_over_return
    push rdi
    pop qword ptr [rsp]
    mov eax, edi
    ret

# The return address changed through `[rdx - 16]` with RDX = RSP + 16.
FN lea_add
    lea rdx, [rsp + 16]
    lock add qword ptr [rdx - 16], 5
    mov eax, edi
    ret

FN lea_store
    lea rdx, [rsp + 16]
    mov qword ptr [rdx - 16], rdi
    mov eax, edi
    ret

# The same address written back unchanged changes nothing.
FN lea_fence
    lea rdx, [rsp + 16]
    lock or qword ptr [rdx - 16], 0
    mov eax, edi
    ret

# A self tail jump: the saves are popped, the function jumps back to its
# own entry and pushes them again. The slots hold the entry values each
# time: nothing is left changed.
FN self_jump
.Lself_jump_entry:
    push rbx
    push rbp
    mov ebx, edi
    lea ebp, [rdi + 1]
    cmp edi, 10
    jge 1f
    add edi, 3
    pop rbp
    pop rbx
    jmp .Lself_jump_entry
1:
    lea eax, [rbx + rbp]
    pop rbp
    pop rbx
    ret
