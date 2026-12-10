# Conditional jumps to code that is not another function, in the form GCC
# gives the cold part of a function (`f.cold`): its own unwind row, which
# starts in the state of a function entered by a call when nothing was
# pushed before the jump. Next to them, one conditional jump to a
# function an exported symbol names.
        .intel_syntax noprefix
        .text
        .globl  lookup
        .type   lookup, @function
lookup:
        .cfi_startproc
        cmp     esi, 4
        ja      lookup.cold
        lea     eax, [rsi + rsi*2]
        add     eax, edi
        ret
        .cfi_endproc
        .size   lookup, .-lookup

        .globl  fetch
        .type   fetch, @function
fetch:
        .cfi_startproc
        test    rdi, rdi
        je      fetch.cold
        mov     rax, qword ptr [rdi]
.Lfetch_back:
        ret
        .cfi_endproc
        .size   fetch, .-fetch

        .globl  wrap
        .type   wrap, @function
wrap:
        .cfi_startproc
        test    edi, edi
        jne     lookup
        mov     eax, -1
        ret
        .cfi_endproc
        .size   wrap, .-wrap

# The cold parts, placed apart as GCC places them.
        .type   lookup.cold, @function
lookup.cold:
        .cfi_startproc
        ud2
        .cfi_endproc
        .size   lookup.cold, .-lookup.cold

        .type   fetch.cold, @function
fetch.cold:
        .cfi_startproc
        mov     rax, -1
        jmp     .Lfetch_back
        .cfi_endproc
        .size   fetch.cold, .-fetch.cold
