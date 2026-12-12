/* Bool arguments whose place differs between System V and Microsoft x64:
   a float before the bool. q_* are the callees. Also linked as a shared
   object, where the calls go through the PLT. */
/* t1-gcc */
/* t1-plt */
/* t1-raw */
#include "t1corpus.h"

/* t1-types */
struct boolpos_unused { int32_t a; };
/* t1-types-end */

T1_NOINLINE T1 int64_t q_fb(float f, _Bool b) { return (int64_t)f + (b ? 100 : 200); }
T1_NOINLINE T1 int64_t q_dib(double d, int64_t i, _Bool b) { return (int64_t)d + i + (b ? 1000 : 2000); }
T1_NOINLINE T1 int64_t q_bfb(_Bool a, float f, _Bool b) { return (a ? 10 : 20) + (int64_t)f + (b ? 1 : 2); }
T1_NOINLINE T1 int64_t q_b(_Bool b) { return b ? 11 : 22; }
T1_NOINLINE T1 int64_t f_fb(_Bool b, float f) { return q_fb(f, b) + 1; }
T1_NOINLINE T1 int64_t f_fb2(float f, _Bool b) { return q_fb(f, b) + 2; }
T1_NOINLINE T1 int64_t f_dib(_Bool b, int64_t i, double d) { return q_dib(d, i, b) + 3; }
T1_NOINLINE T1 int64_t f_bfb(_Bool a, _Bool b, float f) { return q_bfb(b, f, a) + 4; }
T1_NOINLINE T1 int64_t f_cmp(int64_t x, int64_t y, float f) { return q_fb(f, x < y) + 5; }
T1_NOINLINE T1 int64_t f_and2(_Bool a, _Bool b) { return q_b(a && b) + 6; }
T1_NOINLINE T1 int64_t f_pass(_Bool b) { return q_b(b) + 7; }
