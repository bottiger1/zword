/* Bool arguments to callees with a prototype. q_* are the callees; the
   callers compute the argument from a comparison (setcc: already 0/1), a
   mask, a byte load, a shift, pass a bool parameter on (also in a stack
   position: Microsoft x64 5th, System V 7th), negate it, or pass two. Also
   linked as a shared object, where the calls go through the PLT. */
/* t1-gcc */
/* t1-raw */
/* t1-plt */
#include "t1corpus.h"

/* t1-types */
struct boolargs_unused { int32_t a; };
/* t1-types-end */

T1_NOINLINE T1 int64_t q_b(_Bool b) { return b ? 11 : 22; }
T1_NOINLINE T1 int64_t q_b2(_Bool a, _Bool b) { return a * 100 + b * 10 + 1; }
T1_NOINLINE T1 int64_t q_b7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, _Bool g) {
    return a + b + c + d + e + f + (g ? 1000 : 2000);
}
T1_NOINLINE T1 int64_t q_b5(int64_t a, int64_t b, int64_t c, int64_t d, _Bool e) { return a + b + c + d + (e ? 7 : 9); }
T1_NOINLINE T1 int64_t b_lt(int64_t a, int64_t b) { return q_b(a < b) + 1; }
T1_NOINLINE T1 int64_t b_eq32(int32_t a, int32_t b) { return q_b(a == b) * 3; }
T1_NOINLINE T1 int64_t b_and(uint64_t x) { return q_b(x & 1) + 2; }
T1_NOINLINE T1 int64_t b_ne(uint64_t x) { return q_b(x != 0) + 3; }
T1_NOINLINE T1 int64_t b_sh(uint64_t x) { return q_b((_Bool)(x >> 40)) + 4; }
T1_NOINLINE T1 int64_t b_ld(const uint8_t *p) { return q_b(*(const _Bool *)p & 1 ? 1 : 0) + 5; }
T1_NOINLINE T1 int64_t b_ldb(const uint8_t *p) { return q_b(p[3] != 0) + 6; }
T1_NOINLINE T1 int64_t b_pass(_Bool b) { return q_b(b) + 7; }
T1_NOINLINE T1 int64_t b_not(_Bool b) { return q_b(!b) + 8; }
T1_NOINLINE T1 int64_t b_two(_Bool a, _Bool b) { return q_b2(b, a) + 9; }
T1_NOINLINE T1 int64_t b_and2(_Bool a, _Bool b) { return q_b(a && b) + 10; }
T1_NOINLINE T1 int64_t b_st7(_Bool g, int64_t x) { return q_b7(x, 1, 2, 3, 4, 5, g) + 11; }
T1_NOINLINE T1 int64_t b_st5(_Bool e, int64_t x) { return q_b5(x, 1, 2, 3, e) + 12; }
T1_NOINLINE T1 int64_t b_cmp7(int64_t a, int64_t b) { return q_b7(a, b, 2, 3, 4, 5, a > b) + 13; }
