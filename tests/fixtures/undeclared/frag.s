# A function whose second piece has unwind data chained to the first's
# (UNW_FLAG_CHAININFO, written by hand: the assembler's .seh directives do
# not make chained records), a routine that stores registers no parameter
# carries, one that reads only its parameter, one that stores an address
# of its caller's frame, one that branches on the carry flag it was entered
# with, one that sets the flags it branches on, one that fills bytes with
# `rep stosb` in the direction it was entered with and one that clears the
# direction flag first, and two functions that set the direction flag and
# jump to a piece chained to them that fills bytes with `rep stosb`: in
# the direction left by the code before it, or after clearing the flag.
    .intel_syntax noprefix
    .text

    .globl parent
parent:                        # RBX is set here and read by the piece
    push rbx
    sub rsp, 0x20
    mov rbx, rcx
    cmp dword ptr [rcx], 0
    jne piece
    add rsp, 0x20
    pop rbx
    ret
piece:                         # reached by a jump from `parent`
    mov dword ptr [rbx+8], 7
    mov eax, dword ptr [rbx+4]
    add rsp, 0x20
    pop rbx
    ret
piece_end:

    .globl capture
capture:                       # stores the caller's RBX and RBP
    mov qword ptr [rcx], rbx
    mov qword ptr [rcx+8], rbp
    ret
capture_end:

    .globl plain
plain:                         # reads only its parameter
    mov eax, dword ptr [rcx+4]
    ret
plain_end:

    .globl frame
frame:                         # stores the address just above its return address
    lea rax, [rsp+8]
    mov qword ptr [rcx], rax
    ret
frame_end:

    .globl flagged
flagged:                       # branches on the caller's carry flag
    jb flagged_set
    mov eax, 1
    ret
flagged_set:
    xor eax, eax
    ret
flagged_end:

    .globl compared
compared:                      # sets the flags it branches on
    cmp ecx, 3
    jb compared_low
    mov eax, 1
    ret
compared_low:
    xor eax, eax
    ret
compared_end:

    .globl zero_fill
zero_fill:                     # zero_fill(void *at, size_t bytes)
    push rdi
    mov rdi, rcx
    mov rcx, rdx
    xor eax, eax
    rep stosb
    pop rdi
    ret

    .globl zero_fill_cld
zero_fill_cld:                 # the same after `cld`
    push rdi
    cld
    mov rdi, rcx
    mov rcx, rdx
    xor eax, eax
    rep stosb
    pop rdi
    ret

    .globl backward
backward:                      # sets DF; the piece fills backward
    push rdi
    sub rsp, 0x20
    mov rdi, rcx
    mov rcx, rdx
    xor eax, eax
    std
    test rdx, rdx
    jne backward_piece
    cld
    add rsp, 0x20
    pop rdi
    ret
backward_piece:                # reads the DF `backward` set
    rep stosb
    cld
    add rsp, 0x20
    pop rdi
    ret
backward_end:

    .globl forward
forward:                       # sets DF; the piece clears it first
    push rdi
    sub rsp, 0x20
    mov rdi, rcx
    mov rcx, rdx
    xor eax, eax
    std
    test rdx, rdx
    jne forward_piece
    cld
    add rsp, 0x20
    pop rdi
    ret
forward_piece:                 # clears DF, then fills forward
    cld
    rep stosb
    add rsp, 0x20
    pop rdi
    ret
forward_end:

    .section .xdata,"dr"
    .p2align 2
parent_unwind:                 # version 1, prolog 5 bytes, 2 codes
    .byte 1, 5, 2, 0
    .byte 5, 0x32              # sub rsp, 0x20 (UWOP_ALLOC_SMALL)
    .byte 1, 0x30              # push rbx (UWOP_PUSH_NONVOL)
    .p2align 2
piece_unwind:                  # version 1, UNW_FLAG_CHAININFO, no codes
    .byte 0x21, 0, 0, 0
    .long parent@IMGREL
    .long piece@IMGREL
    .long parent_unwind@IMGREL
    .p2align 2
fill_unwind:                   # version 1, prolog 5 bytes, 2 codes
    .byte 1, 5, 2, 0
    .byte 5, 0x32              # sub rsp, 0x20 (UWOP_ALLOC_SMALL)
    .byte 1, 0x70              # push rdi (UWOP_PUSH_NONVOL)
    .p2align 2
backward_piece_unwind:         # chained to `backward`
    .byte 0x21, 0, 0, 0
    .long backward@IMGREL
    .long backward_piece@IMGREL
    .long fill_unwind@IMGREL
    .p2align 2
forward_piece_unwind:          # chained to `forward`
    .byte 0x21, 0, 0, 0
    .long forward@IMGREL
    .long forward_piece@IMGREL
    .long fill_unwind@IMGREL
    .p2align 2
leaf_unwind:                   # version 1, no prolog
    .byte 1, 0, 0, 0

    .section .pdata,"dr"
    .long parent@IMGREL
    .long piece@IMGREL
    .long parent_unwind@IMGREL
    .long piece@IMGREL
    .long piece_end@IMGREL
    .long piece_unwind@IMGREL
    .long capture@IMGREL
    .long capture_end@IMGREL
    .long leaf_unwind@IMGREL
    .long plain@IMGREL
    .long plain_end@IMGREL
    .long leaf_unwind@IMGREL
    .long frame@IMGREL
    .long frame_end@IMGREL
    .long leaf_unwind@IMGREL
    .long flagged@IMGREL
    .long flagged_end@IMGREL
    .long leaf_unwind@IMGREL
    .long compared@IMGREL
    .long compared_end@IMGREL
    .long leaf_unwind@IMGREL
    .long backward@IMGREL
    .long backward_piece@IMGREL
    .long fill_unwind@IMGREL
    .long backward_piece@IMGREL
    .long backward_end@IMGREL
    .long backward_piece_unwind@IMGREL
    .long forward@IMGREL
    .long forward_piece@IMGREL
    .long fill_unwind@IMGREL
    .long forward_piece@IMGREL
    .long forward_end@IMGREL
    .long forward_piece_unwind@IMGREL

    .section .drectve
    .ascii " -export:parent -export:capture -export:plain -export:frame -export:flagged -export:compared -export:zero_fill -export:zero_fill_cld -export:backward -export:forward"
