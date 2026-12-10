/* Functions whose text has a likelier rendering than the exact one, for
   the readable fixture (see README.md). Each is written in assembly so
   the code is fixed whatever the compiler. */

#if defined(_WIN32)
#define PTR0 "%rcx"
#define START ""
#define END ""
#else
#define PTR0 "%rdi"
/* Unwind rows, so that each function starts a row of its own. */
#define START ".cfi_startproc\n"
#define END ".cfi_endproc\n"
#endif

#define FUNCTION(name, body) \
    __asm__(".text\n.p2align 4\n" #name ":\n" START body END);

int differ(float a, float b);
int precise_equal(float a, float b);
void release(void **object);
long counted(long *object);

/* Inequality without a parity test, as fast floating-point code compiles
   `a != b`. */
FUNCTION(differ, "  xorl %eax, %eax\n  ucomiss %xmm1, %xmm0\n  setne %al\n  ret\n")
/* Equality with the parity test, as precise code compiles `a == b`: the
   image's compares are not all fast floating-point ones. */
FUNCTION(precise_equal,
         "  ucomiss %xmm1, %xmm0\n  jp 1f\n  jne 1f\n  movl $1, %eax\n  ret\n"
         "1:\n  xorl %eax, %eax\n  ret\n")
/* Returns nothing when the object is null, else tail-calls its second
   virtual function: `if (!o) return; o->vtable[1](o);`. */
FUNCTION(release,
         "  testq " PTR0 ", " PTR0 "\n  je 1f\n  movq (" PTR0 "), %rax\n  jmpq *8(%rax)\n"
         "1:\n  ret\n")
/* Returns a field on one path and nothing on the other. */
FUNCTION(counted,
         "  cmpq $0, (" PTR0 ")\n  je 1f\n  movq 8(" PTR0 "), %rax\n  ret\n1:\n  ret\n")

/* Takes the address of each so no caller decides its result. */
__attribute__((visibility("default"))) const void *entry(int which) {
    static const void *const table[] = {differ, precise_equal, release, counted};
    return table[which & 3];
}
