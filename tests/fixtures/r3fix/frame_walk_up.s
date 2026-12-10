# int wu(unsigned n) { int a[8]; a[0] = 7; a[7] = 1; int *p = &a[3];
#                      while (n--) { *p = 0; p++; } return a[0]; }
# as clang -O1 compiles wd, with the step upward (defined for n <= 5).
        .text
        .globl  wu
        .type   wu,@function
        .p2align 4
wu:
        movl    $7, -40(%rsp)
        movl    $1, -12(%rsp)
        testl   %edi, %edi
        je      .Ldone
        leaq    -28(%rsp), %rax
.Lloop:
        movl    $0, (%rax)
        addq    $4, %rax
        decl    %edi
        jne     .Lloop
.Ldone:
        movl    -40(%rsp), %eax
        retq
        .size   wu, .-wu
        .section .note.GNU-stack,"",@progbits
