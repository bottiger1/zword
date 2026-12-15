/* Explicit fences between memory accesses: MFENCE, LFENCE and SFENCE from
   their SSE intrinsics (the compiler builtins <emmintrin.h> wraps), and a
   sequentially consistent thread fence, which compilers emit as MFENCE or
   as a locked OR of the stack. The text prints each as the builtin of the
   image's compiler, between the accesses it orders. */
/* t1-gcc */
#include "t1corpus.h"

struct box { int64_t a; int64_t b; int32_t flag; };

T1_NOINLINE T1 int64_t f_mfence(struct box *p, int64_t v) { p->a = v; __builtin_ia32_mfence(); return p->b; }
T1_NOINLINE T1 int64_t f_lfence(struct box *p) { int64_t x = p->a; __builtin_ia32_lfence(); return x + p->b; }
T1_NOINLINE T1 void f_sfence(struct box *p, int64_t v) { p->a = v; __builtin_ia32_sfence(); p->flag = 1; }
T1_NOINLINE T1 int64_t f_seq_cst(struct box *p, int64_t v) { p->a = v; __atomic_thread_fence(__ATOMIC_SEQ_CST); return p->b; }
T1_NOINLINE T1 int32_t f_poll(struct box *p, int32_t n) {
    int32_t s = 0;
    for (int32_t i = 0; i < (n & 7); i++) {
        __builtin_ia32_lfence();
        s += p->flag;
    }
    return s;
}
