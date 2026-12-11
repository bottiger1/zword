/* A float or double parameter whose register the code reads whole: the
   n_ functions read the lanes above the scalar, which the conventions
   leave as the caller's data; the o_ functions read the scalar alone.
   Also built by GCC. */
/* t1-gcc */
#include "t1corpus.h"

/* t1-types */
struct lanes_unused { int32_t a; };
/* t1-types-end */

T1_NOINLINE T1 int64_t n_mask(float f) { int64_t r; __asm__("movmskps %1, %k0" : "=r"(r) : "x"(f)); return r & 0xf; }
T1_NOINLINE T1 int64_t n_mix(float f, int64_t k) { int64_t r; __asm__("movmskps %1, %k0" : "=r"(r) : "x"(f)); return (r & 6) + k; }
T1_NOINLINE T1 int64_t n_dmask(double d) { int64_t r; __asm__("movmskpd %1, %k0" : "=r"(r) : "x"(d)); return r; }
T1_NOINLINE T1 int64_t n_movq(float f) { int64_t r; __asm__("movq %1, %0" : "=r"(r) : "x"(f)); return r; }
T1_NOINLINE T1 int64_t n_dsq(double d) { int64_t r; __asm__("pextrq $1, %1, %0" : "=r"(r) : "x"(d)); return r; }
T1_NOINLINE T1 int64_t n_shuf(float f) { float g; __asm__("shufps $0x55, %0, %0" : "=x"(g) : "0"(f)); return (int64_t)g; }
T1_NOINLINE T1 int64_t o_mask(float f) { int64_t r; __asm__("movmskps %1, %k0" : "=r"(r) : "x"(f)); return r & 1; }
T1_NOINLINE T1 int64_t o_bcast(float f) { float g; __asm__("shufps $0, %0, %0" : "=x"(g) : "0"(f)); return (int64_t)g; }
T1_NOINLINE T1 int64_t o_both(float f) { uint32_t b; __builtin_memcpy(&b, &f, 4); return (int64_t)(f * 2.0f) + (b >> 31); }
