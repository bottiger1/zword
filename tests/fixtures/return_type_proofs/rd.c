/* Instructions kept for their side effect that leave a value in RAX. */
#include <immintrin.h>
#define EXPORT __attribute__((visibility("default")))
EXPORT void r_rdrand(void) { unsigned int x; _rdrand32_step(&x); }
EXPORT int r_rdrand_i(void) { unsigned int x; _rdrand32_step(&x); return x; }
EXPORT void r_rdtsc(void) { (void)__rdtsc(); }
EXPORT void r_xchg(int *p) { __atomic_exchange_n(p, 1, __ATOMIC_SEQ_CST); }
EXPORT void r_fetchadd(int *p) { __atomic_fetch_add(p, 1, __ATOMIC_SEQ_CST); }
EXPORT void r_fetchor(int *p) { __atomic_fetch_or(p, 4, __ATOMIC_SEQ_CST); }
