# A result returned in memory, as GCC -fipa-ra compiles it: the caller keeps
# the result pointer in RCX across a local leaf it knows leaves RCX alone,
# and copies it to RAX for the return. Assembled with
# gcc -shared -nostdlib -o hidden_elf.so hidden_elf.s (build.sh).
        .intel_syntax noprefix
        .text

        .type   blend, @function
blend:                                  # packed work, RCX untouched
        movups  xmm0, [rdi]
        movups  xmm1, [rsi]
        shufps  xmm0, xmm0, 0x1b
        movhps  xmm1, [rsi + 8]
        mulps   xmm0, xmm1
        movups  [rdx], xmm0
        ret
        .size   blend, .-blend

        .globl  make
        .type   make, @function
make:                                   # struct quad make(a, b): RAX = RDI
        mov     rcx, rdi
        mov     rdi, rsi
        mov     rsi, rdx
        mov     rdx, rcx
        call    blend
        mov     rax, rcx
        ret
        .size   make, .-make

        .globl  fill                    # counter-case: void, RAX untouched
        .type   fill, @function
fill:
        sub     rsp, 8
        call    blend
        add     rsp, 8
        ret
        .size   fill, .-fill
        .section .note.GNU-stack,"",@progbits
