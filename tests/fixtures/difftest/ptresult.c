/* Typed float and double results, and float, double and bool parameters
   in every place the conventions pass them: a result returned as its value
   or handed on from a call, parameters passed to calls, clobbered by a call
   and re-read, reassigned, ten doubles, System V integer and float mixes
   past the registers, Microsoft x64 mixed positions, compare and select,
   bools as numbers; the g_ functions are the same with integer results.
   Also built by GCC. */
/* t1-raw */
/* t1-gcc */
#include "t1corpus.h"

/* t1-types */
struct ptr_unused { int32_t a; };
/* t1-types-end */


T1_NOINLINE T1 double k_d(double d, int64_t k) { return d * 3.0 - (double)k; }
T1_NOINLINE T1 double k_one(double d) { return d + 0.5; }

/* value and bits of the same parameter */
T1_NOINLINE T1 int64_t f_both(float f) { uint32_t b; __builtin_memcpy(&b, &f, 4); return (int64_t)(f * 2.0f) + (b >> 31); }
T1_NOINLINE T1 int64_t d_both(double d) { uint64_t b; __builtin_memcpy(&b, &d, 8); return (int64_t)d + (int64_t)(b >> 52); }
/* passed through to a call, unchanged and changed */
T1_NOINLINE T1 double f_pass(double d, int64_t k) { return k_d(d, k + 1); }
T1_NOINLINE T1 double f_pass2(int64_t k, double d) { return k_d(d * 0.5, k); }
/* clobbered by a call, read back from its spill */
T1_NOINLINE T1 double f_spill(double d, double e) { double r = k_one(e); return r * d + e; }
/* reassigned */
T1_NOINLINE T1 int64_t f_reas(double d, int64_t n) { for (int64_t i = 0; i < (n & 7); i++) d = d * 1.5 + 1.0; return (int64_t)d; }
/* many floats: SysV puts the 9th and 10th on the stack; mixed with integers */
T1_NOINLINE T1 int64_t f_many(double a, double b, double c, double d, double e, double f, double g, double h,
                              double i, double j) {
    return (int64_t)(a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7 + h * 8 + i * 9 + j * 10);
}
T1_NOINLINE T1 int64_t f_mix(int64_t a, double b, int64_t c, float d, int64_t e, double f) {
    return a + (int64_t)b * 2 + c * 3 + (int64_t)d * 4 + e * 5 + (int64_t)f * 6;
}
T1_NOINLINE T1 int64_t f_mix7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, double x,
                              int64_t g, double y) {
    return a + b + c + d + e + f + g * 7 + (int64_t)(x * 3) + (int64_t)(y * 5);
}
/* SysV: a double and an integer both past the registers, the double first on the stack (stack_8 = p9,
   stack_10 = g) and the other order */
T1_NOINLINE T1 int64_t f_ovf(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, double x1, double x2,
                             double x3, double x4, double x5, double x6, double x7, double x8, double p9, int64_t g) {
    return a + b + c + d + e + f + (int64_t)(x1 + x2 + x3 + x4 + x5 + x6 + x7 + x8) + (int64_t)(p9 * 100.0) + g * 7;
}
T1_NOINLINE T1 int64_t f_ovf2(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, double x1,
                              double x2, double x3, double x4, double x5, double x6, double x7, double x8, double p9) {
    return a + b + c + d + e + f + g * 7 + (int64_t)(x1 + x2 + x3 + x4 + x5 + x6 + x7 + x8) + (int64_t)(p9 * 100.0);
}
/* compare and select */
T1_NOINLINE T1 int64_t f_cmp2(double a, float b) { return a < (double)b ? 1 : (a > (double)b ? 2 : 3); }
T1_NOINLINE T1 double f_sel(double a, double b, int64_t k) { return k & 1 ? a : b; }
/* bool parameters used as numbers */
T1_NOINLINE T1 int64_t b_num(_Bool b, int64_t v) { return b * v + b; }
T1_NOINLINE T1 int64_t b_two(_Bool a, _Bool b) { return a + 2 * b; }
/* the same with an integer result, so the harness checks the parameter use (double results are a separate finding) */
T1_NOINLINE T1 int64_t g_pass(double d, int64_t k) { return (int64_t)k_d(d, k + 1); }
T1_NOINLINE T1 int64_t g_pass2(int64_t k, double d) { return (int64_t)(k_d(d * 0.5, k) * 4.0); }
T1_NOINLINE T1 int64_t g_spill(double d, double e) { double r = k_one(e); return (int64_t)(r * d + e); }
T1_NOINLINE T1 int64_t g_spill2(double d, float f, int64_t k) { double r = k_one(d); return (int64_t)(r * f) + (int64_t)(d * k) + (int64_t)f; }
T1_NOINLINE T1 int64_t g_sel(double a, double b, int64_t k) { double r = k & 1 ? a : b; uint64_t u; __builtin_memcpy(&u, &r, 8); return (int64_t)u; }
T1_NOINLINE T1 int64_t g_fbits2(float a, float b) { uint32_t x, y; __builtin_memcpy(&x, &a, 4); __builtin_memcpy(&y, &b, 4); return (int64_t)(x ^ y) + (int64_t)(a - b); }
