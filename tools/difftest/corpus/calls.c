/* Calls: integer and floating-point arguments interleaved (System V
 * assigns them separately, Microsoft x64 by position), more arguments than
 * registers, floating-point results, results used in further arithmetic,
 * calls in loops and conditions, and calls through a table of function
 * pointers. Callees are kept out of line. */
#include "t1corpus.h"

T1_NOINLINE T1 double cl_mix4(int32_t a, double b, int64_t c, float d) { return a * b + (double)c - d; }
T1_NOINLINE T1 float cl_ffi(float a, float b, int32_t c) { return a * 2.0f - b + (float)c; }
T1_NOINLINE T1 int32_t cl_ids(int32_t a, double b, int32_t c) {
    return (int32_t)((uint32_t)a * 3 + (uint32_t)c - (b > 0.0 ? 1u : b < 0.0 ? 2u : 4u));
}
T1_NOINLINE T1 int64_t cl_eight(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g,
                                int64_t h) {
    return (int64_t)((uint64_t)a - (uint64_t)b * 2 + (uint64_t)c * 3 - (uint64_t)d * 4 + (uint64_t)e * 5 -
                     (uint64_t)f * 6 + (uint64_t)g * 7 - (uint64_t)h * 8);
}
T1_NOINLINE T1 double cl_ten_d(double a, double b, double c, double d, double e, double f, double g, double h,
                               double i, double j) {
    return a - b + c * 2 - d + e * 3 - f + g * 4 - h + i * 5 - j;
}
T1_NOINLINE T1 int32_t cl_narrow(int8_t a, uint16_t b, _Bool c) { return a * 1000 + b + (c ? 7 : 0); }
T1_NOINLINE T1 double cl_many_mixed(int32_t a, float b, int32_t c, double d, int32_t e, float f, int32_t g,
                                    double h) {
    return a + b * c + d - e * f + g / 2 + h;
}
T1_NOINLINE T1 int32_t cl_ptr(const int32_t *p, int32_t i) { return (int32_t)((uint32_t)p[i & 7] * 2); }
T1_NOINLINE T1 void cl_out(int32_t *out, double v) { *out = v > 0.0 && v < 1000.0 ? (int32_t)v : -1; }

T1 double cl_call_mix4(int32_t x, double y) { return cl_mix4(x, y, (int64_t)x * 3, (float)y) + 1.0; }
T1 double cl_call_mix4_swapped(double y, int32_t x) { return cl_mix4(x & 0xff, y * 0.5, -5, 2.5f) * 2.0; }
T1 float cl_call_ffi(float a, int32_t c) { return cl_ffi(a, a + 1.0f, c & 0xffff) - 3.0f; }
T1 int32_t cl_call_ids(int32_t a, double b) { return cl_ids((a & 0xfffff) + 1, b, a & 0xff); }
T1 int64_t cl_call_eight(int64_t x) { return cl_eight(x, 1, 2, 3, 4, 5, 6, (int64_t)((uint64_t)x + 7)); }
T1 int64_t cl_call_eight_args(int32_t a, int32_t b) {
    return cl_eight(a, b, (int64_t)a * 2, (int64_t)b * 3, -1, -2, a, b);
}
T1 double cl_call_ten(double x, double y) { return cl_ten_d(x, y, x, y, 1.0, 2.0, x, -y, 0.5, x); }
T1 int32_t cl_call_narrow(int32_t a) { return cl_narrow((int8_t)a, (uint16_t)(a >> 8), a < 0); }
T1 double cl_call_many_mixed(int32_t a, double b) {
    return cl_many_mixed(a & 0xffff, (float)b, 3, b, -(a & 0xff), 0.25f, a & 0x7fff, -b);
}
T1 int32_t cl_call_in_loop(const int32_t *p, int32_t n) {
    int32_t s = 0;
    for (int32_t i = 0; i < (n & 15); i++) s += cl_ptr(p, i) & 0xffff;
    return s;
}
T1 int32_t cl_call_out(double v) {
    int32_t r = 5;
    cl_out(&r, v);
    return r + 1;
}
T1 int32_t cl_call_cond(double a, double b) {
    if (cl_mix4(1, a, 0, 0.0f) > b) return 1;
    return 2;
}
T1 double cl_call_chain(double a) { return cl_mix4(2, cl_mix4(1, a, 3, 1.0f), 4, (float)a); }

T1_NOINLINE T1 int32_t cl_op_add(int32_t a, int32_t b) { return (int32_t)((uint32_t)a + (uint32_t)b); }
T1_NOINLINE T1 int32_t cl_op_sub(int32_t a, int32_t b) { return (int32_t)((uint32_t)a - (uint32_t)b); }
T1_NOINLINE T1 int32_t cl_op_xor(int32_t a, int32_t b) { return a ^ b; }
T1_NOINLINE T1 int32_t cl_op_and(int32_t a, int32_t b) { return a & b; }
static int32_t (*const cl_ops[4])(int32_t, int32_t) = {cl_op_add, cl_op_sub, cl_op_xor, cl_op_and};
T1 int32_t cl_call_table(int32_t k, int32_t a, int32_t b) { return cl_ops[k & 3](a, b); }
T1 int32_t cl_call_pointer(int32_t a) {
    int32_t (*f)(int32_t, int32_t) = a & 1 ? cl_op_xor : cl_op_sub;
    return (int32_t)((uint32_t)f(a, 3) + (uint32_t)cl_ops[(a >> 1) & 3](a, 5));
}
