# A cold part whose owner enters it by a short jump, which the scan for
# jumps into parts does not read, and a function whose `movabs` immediate
# holds the bytes of a `jmp rel32` into the part, at no instruction
# boundary. The part has its own call-site table with a landing pad.
        .intel_syntax noprefix
        .text
        .globl  owner
        .type   owner, @function
owner:
        .cfi_startproc
        push    rbp
        .cfi_def_cfa_offset 16
        .cfi_offset rbp, -16
        mov     rbp, rsp
        .cfi_def_cfa_register rbp
        test    edi, edi
        jne     owner.cold
        xor     eax, eax
.Lback:
        pop     rbp
        .cfi_def_cfa rsp, 8
        ret
        .cfi_endproc
        .size   owner, .-owner

owner.cold:
        .cfi_startproc
        .cfi_lsda 0x1b, .Llsda
        .cfi_def_cfa rbp, 16
        .cfi_offset rbp, -16
.Lcall:
        call    helper
.Lcall_end:
        mov     eax, -1
        jmp     .Lback
.Lpad:
        mov     eax, -2
        jmp     .Lback
        .cfi_endproc

        .type   helper, @function
helper:
        .cfi_startproc
        ret
        .cfi_endproc
        .size   helper, .-helper

        .globl  decoy
        .type   decoy, @function
decoy:
        .cfi_startproc
.Lmovabs:
        .byte   0x48, 0xb8, 0xe9
        .long   owner.cold - (.Lmovabs + 7)
        .byte   0, 0, 0
        ret
        .cfi_endproc
        .size   decoy, .-decoy

        .section .gcc_except_table, "a", @progbits
.Llsda:
        .byte   0xff
        .byte   0xff
        .byte   0x01
        .uleb128 .Lsites_end - .Lsites
.Lsites:
        .uleb128 .Lcall - owner.cold
        .uleb128 .Lcall_end - .Lcall
        .uleb128 .Lpad - owner.cold
        .uleb128 0
.Lsites_end:
