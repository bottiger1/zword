/* String instructions for the inline_mem fixture (see README.md): `rep
   stos` and `rep movs` the way compilers inline memset and memcpy, written
   in assembly so the instructions are exactly these. */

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

void zero_block(void *p);
void fill_bytes(void *p, int c, unsigned long n);
void fill_ones(void *p);
void fill_mixed(void *p);
void copy_words(void *d, const void *s, unsigned long n);
void copy_backward(void *d, const void *s);
void *zero_to_end(void *p);
void zero_then_tail(void *p);

/* memset(p + 0x128, 0, 0x100) as rep stosq. */
FUNCTION(zero_block,
         "  xor %eax, %eax\n  mov $0x20, %ecx\n  add $0x128, %rdi\n  rep stosq\n")
/* memset(p, c, n) as rep stosb. */
FUNCTION(fill_bytes, "  mov %esi, %eax\n  mov %rdx, %rcx\n  rep stosb\n")
/* memset(p, 1, 0x20) as rep stosq of 0x0101010101010101. */
FUNCTION(fill_ones,
         "  movabs $0x0101010101010101, %rax\n  mov $4, %ecx\n  rep stosq\n")
/* Elements whose bytes differ: no memset. */
FUNCTION(fill_mixed, "  mov $0x1234, %eax\n  mov $4, %ecx\n  rep stosq\n")
/* memcpy(d, s, n * 8) as rep movsq. */
FUNCTION(copy_words, "  mov %rdx, %rcx\n  rep movsq\n")
/* A backward copy (direction flag set): no memcpy. */
FUNCTION(copy_backward, "  std\n  mov $8, %ecx\n  rep movsb\n  cld\n")
/* memset(p, 0, 0x20), returning where the stores ended (rdi after) less
   the count left (rcx after, 0). */
FUNCTION(zero_to_end,
         "  xor %eax, %eax\n  mov $4, %ecx\n  rep stosq\n  mov %rdi, %rax\n"
         "  sub %rcx, %rax\n")
/* memset(p, 0, 0x20), then a 32-bit zero right after the bytes: the end
   pointer is read inside the address of a store. */
FUNCTION(zero_then_tail,
         "  xor %eax, %eax\n  mov $4, %ecx\n  rep stosq\n  movl $0, (%rdi)\n")

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

EXPORT int entry(void) {
    static unsigned char block[0x400];
    zero_block(block);
    fill_bytes(block, 7, 9);
    fill_ones(block);
    fill_mixed(block);
    copy_words(block, block + 0x200, 4);
    copy_backward(block + 0x100, block + 0x80);
    zero_then_tail(block + 0x300);
    return block[3] + *(unsigned char *)zero_to_end(block);
}
