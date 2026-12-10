/* 128-bit SSE stores for the wide_stores fixture (see README.md): two
   64-bit values joined in an XMM register and stored at once, the way
   compilers merge adjacent field stores, written in assembly so the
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

struct dog {
    const char *name;
    void (*bark)(void);
    long a, b;
};

void bark_impl(void);
void init_named(struct dog *d);
void pair_store(long *p, long a, long b);
void global_pair(struct dog *d);
void vector_add(int *p, const int *q);
void narrow_store(int *p, int x);
void copy16(struct dog *d, const struct dog *s);
void pointer_pair(struct dog *d);
void swap_halves(long *p, const long *q);

long counter;
static const char rex[] = "rex";
const void *const pointers[2] __attribute__((aligned(16))) = {rex, bark_impl};

/* The function the named store points at. */
void bark_impl(void) { counter++; }

/* d->name = "rex"; d->bark = bark_impl; d->a = d->b = 0; */
FUNCTION(init_named,
         "  lea rex(%rip), %rax\n  movq %rax, %xmm0\n  lea bark_impl(%rip), %rax\n"
         "  movq %rax, %xmm1\n  punpcklqdq %xmm1, %xmm0\n  movups %xmm0, (%rdi)\n"
         "  xorps %xmm0, %xmm0\n  movups %xmm0, 0x10(%rdi)\n")
/* p[1] = a; p[2] = b; */
FUNCTION(pair_store,
         "  movq %rsi, %xmm0\n  movq %rdx, %xmm1\n  punpcklqdq %xmm1, %xmm0\n"
         "  movups %xmm0, 8(%rdi)\n")
/* d->name = (const char *)counter; d->bark = bark_impl; (a loaded half) */
FUNCTION(global_pair,
         "  movq counter(%rip), %xmm0\n  lea bark_impl(%rip), %rax\n  movq %rax, %xmm1\n"
         "  punpcklqdq %xmm1, %xmm0\n  movups %xmm0, (%rdi)\n")
/* A packed sum: a real vector, stored whole. */
FUNCTION(vector_add, "  movdqu (%rdi), %xmm0\n  movdqu (%rsi), %xmm1\n  paddd %xmm1, %xmm0\n"
                     "  movdqu %xmm0, (%rdi)\n")
/* One 32-bit value and zeros: no 64-bit halves, stored whole. */
FUNCTION(narrow_store, "  movd %esi, %xmm0\n  movups %xmm0, (%rdi)\n")
/* *d = *s for 16 bytes: a copy, stored whole. */
FUNCTION(copy16, "  movups (%rsi), %xmm0\n  movups %xmm0, (%rdi)\n")
/* Two pointers of writable data, loaded and stored as 16 bytes. */
FUNCTION(pointer_pair, "  movaps pointers(%rip), %xmm0\n  movups %xmm0, (%rdi)\n")
/* p[1] = q[0]; p[0] = q[1]; from one 16-byte load read a lane at a time
   (XMM0 is cleared before the return, so nothing reads the load whole). */
FUNCTION(swap_halves, "  movups (%rsi), %xmm0\n  movq %xmm0, 8(%rdi)\n  movhps %xmm0, (%rdi)\n"
                      "  xorps %xmm0, %xmm0\n")

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#else
#define EXPORT __attribute__((visibility("default")))
#endif

EXPORT int entry(void) {
    static struct dog dogs[4];
    static long longs[4];
    static int ints[8];
    init_named(&dogs[0]);
    pair_store(longs, 3, 4);
    global_pair(&dogs[1]);
    vector_add(ints, ints + 4);
    narrow_store(ints, 5);
    copy16(&dogs[2], &dogs[1]);
    pointer_pair(&dogs[3]);
    swap_halves(longs, longs + 2);
    return ints[1] + (int)longs[2] + (int)dogs[2].a;
}
