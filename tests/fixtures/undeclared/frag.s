# A function whose second piece has unwind data chained to the first's
# (UNW_FLAG_CHAININFO, written by hand: the assembler's .seh directives do
# not make chained records), a routine that stores registers no parameter
# carries, one that reads only its parameter, and one that stores an
# address of its caller's frame.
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

    .section .drectve
    .ascii " -export:parent -export:capture -export:plain -export:frame"
