/* String instructions for the inline_cmp fixture (see README.md): `repz
   cmpsb` the way compilers inline a memcmp of a known length, and a `rep
   stosq` whose count register is read after it, written in assembly so the
   instructions are exactly these. */

#if defined(_WIN32)
/* Win64: the arguments arrive in rcx, rdx and r8; rdi and rsi are saved. */
#define ENTER "  push %rdi\n  push %rsi\n  mov %rcx, %rdi\n  mov %rdx, %rsi\n  mov %r8, %rdx\n"
#define LEAVE "  pop %rsi\n  pop %rdi\n"
#else
#define ENTER ""
#define LEAVE ""
#endif

#define FUNCTION(name, body) \
    __asm__(".text\n.p2align 4\n" #name ":\n" ENTER body LEAVE "  ret\n");

int order(const void *a, const void *b);
int same(const void *a, const void *b);
long left(const void *a, const void *b);
unsigned long zero_counted(void *p, const unsigned long *n);
int same_words(const void *a, const void *b);
int order_words(const void *a, const void *b);

/* memcmp(a, b, 11) as its sign: seta less setb. */
FUNCTION(order, "  mov $11, %ecx\n  mov %rdi, %rax\n  mov %rsi, %rdi\n  mov %rax, %rsi\n"
                "  repz cmpsb\n  seta %al\n  setb %dl\n  sub %dl, %al\n  movsbl %al, %eax\n")
/* memcmp(a, b, 5) == 0. */
FUNCTION(same, "  mov $5, %ecx\n  mov %rdi, %rax\n  mov %rsi, %rdi\n  mov %rax, %rsi\n"
               "  repz cmpsb\n  sete %al\n  movzbl %al, %eax\n")
/* The count left after the first difference is read: not a memcmp. */
FUNCTION(left, "  mov $7, %ecx\n  repz cmpsb\n  mov %rcx, %rax\n")
/* memset(p, 0, *n * 8) as rep stosq, then the count left (0), read twice. */
FUNCTION(zero_counted, "  mov (%rsi), %rcx\n  xor %eax, %eax\n  rep stosq\n  mov %rcx, %rax\n"
                       "  imul %rcx, %rax\n")
/* memcmp(a, b, 24) == 0 as repz cmpsq of 3 elements. */
FUNCTION(same_words, "  mov $3, %ecx\n  repz cmpsq\n  sete %al\n  movzbl %al, %eax\n")
/* repz cmpsq read as an order: elements compare as integers, not as their
   bytes in memory order, so not a memcmp. */
FUNCTION(order_words, "  mov $3, %ecx\n  repz cmpsq\n  seta %al\n  movzbl %al, %eax\n")

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

EXPORT long entry(void) {
    static unsigned char block[64];
    static const unsigned long n = 4;
    return order(block, block + 16) + same(block, block + 32) + left(block, block + 8) +
           (long)zero_counted(block, &n) + same_words(block, block + 8) +
           order_words(block, block + 24);
}
