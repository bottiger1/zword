# A function whose conditional jump enters code with an unwind row of its
# own (unchained) and nothing allocated, so the row proves a function
# starts there and the jump is a tail call. That code reads EAX, which the
# function computed: a register no convention passes. Hand-written; MSVC
# gives such a separated part a chained row. The call is shown with the
# arguments the convention passes, as for any callee (the `microsoft_x64`
# assumption).
        .intel_syntax noprefix
        .text
        .globl  entry
        .p2align 4
entry:
        xor     eax, eax
        ret

        .globl  squares
        .p2align 4
        .seh_proc squares
squares:
        sub     rsp, 8
        .seh_stackalloc 8
        .seh_endprologue
        mov     eax, ecx
        imul    eax, eax
        add     rsp, 8
        cmp     ecx, 5
        jg      squares_part
        ret
        .seh_endproc

        .p2align 4
        .seh_proc squares_part
squares_part:
        sub     rsp, 8
        .seh_stackalloc 8
        .seh_endprologue
        add     eax, 7
        add     rsp, 8
        ret
        .seh_endproc
