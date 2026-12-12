/* Fixture: floats handed on through a pointer in each position, under
 * integers set on some paths, shift counts and calls kept over; and the
 * narrow stack arguments compilers write. */
/* t1-raw */
#include "t1corpus.h"

T1_NOINLINE T1 double kd(double a, int64_t b) {
    return a * 2.0 + (double)b;
}
T1_NOINLINE T1 double kd3(double a, double b, int64_t c) {
    return a * 2.0 + b * 3.0 + (double)c;
}
T1_NOINLINE T1 double kd4(int64_t c, double a) {
    return a * 5.0 - (double)c;
}
T1_NOINLINE T1 int64_t loc1(int64_t x) {
    return x * 7 + 1;
}
double (*volatile gpd)(double, int64_t) = kd;
double (*volatile gpd3)(double, double, int64_t) = kd3;
double (*volatile gpd4)(int64_t, double) = kd4;

/* XMM0 written on one path only. */
T1 double f_onepath(double a, int64_t b, int64_t c) {
    if (c & 1) a = a * 2.0;
    return gpd(a, b + 1);
}
/* RCX a shift count on every path. */
T1 double f_shift(double a, int64_t b, int64_t s) {
    return gpd(a, b << (s & 63));
}
/* RCX a shift count on one path only. */
T1 double f_shift_some(double a, int64_t b, int64_t s) {
    int64_t k = b;
    if (s > 3) k = b << (s & 63);
    return gpd(a, k);
}
/* A known call in between. */
T1 double f_between(double a, int64_t b) {
    int64_t k = loc1(b);
    return gpd(a, k);
}
/* Two floats, the second written on one path. */
T1 double f_two(double a, double b, int64_t c) {
    if (c & 2) b = b + 1.0;
    return gpd3(a, b, c);
}
/* Position 1 integer set; the float rides in position 2 untouched. */
T1 double f_pos2(int64_t c, double a) {
    return gpd4(c * 3, a);
}
/* Position 1 integer set on one path only; float in position 2 untouched. */
T1 double f_pos2_some(int64_t c, double a) {
    int64_t k = c;
    if (c > 9) k = c * 3;
    return gpd4(k, a);
}

/* XMM0 kept over a call on one path; RCX the earlier call's argument. */
T1 double f_cond_call(double a, int64_t b) {
    if (b > 5) b = loc1(b);
    return gpd(a, b);
}
/* Shift count chosen without a branch. */
T1 double f_shift_select(double a, int64_t b, int64_t s) {
    return gpd(a, s > 3 ? b << (s & 63) : b << 1);
}
/* Narrow stack arguments written by the compiler. */
#if defined(_WIN32)
T1_NOINLINE T1 int64_t kn(int64_t a, int64_t b, int64_t c, int64_t d, int8_t e, int16_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
T1_NOINLINE T1 int64_t kb(int64_t a, int64_t b, int64_t c, int64_t d, _Bool e, uint8_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
T1_NOINLINE T1 int64_t ki(int64_t a, int64_t b, int64_t c, int64_t d, int32_t e, uint32_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * (int64_t)e + 13 * (int64_t)f;
}
T1_NOINLINE T1 float kf(int64_t a, int64_t b, int64_t c, int64_t d, float e, float f) {
    return (float)a + e * 2.0f + f * 3.0f;
}
int64_t (*volatile gpn)(int64_t, int64_t, int64_t, int64_t, int8_t, int16_t) = kn;
int64_t (*volatile gpi)(int64_t, int64_t, int64_t, int64_t, int32_t, uint32_t) = ki;
float (*volatile gpf)(int64_t, int64_t, int64_t, int64_t, float, float) = kf;
T1 int64_t n_direct(int64_t a, int64_t b, int64_t c, int64_t d) {
    return kn(a, b, c, d, (int8_t)(a + b), (int16_t)(c - d)) + 1;
}
T1 int64_t n_bool(int64_t a, int64_t b, int64_t c, int64_t d) {
    return kb(a, b, c, d, a > b, (uint8_t)d) + 1;
}
T1 int64_t n_ptr(int64_t a, int64_t b, int64_t c, int64_t d) {
    return gpn(a, b, c, d, (int8_t)(a + b), (int16_t)(c - d)) + 1;
}
T1 int64_t n_ptr32(int64_t a, int64_t b, int64_t c, int64_t d) {
    return gpi(a, b, c, d, (int32_t)(a + b), (uint32_t)(c - d)) + 1;
}
T1 int64_t n_ptrf(int64_t a, int64_t b, int64_t c, int64_t d) {
    float r = gpf(a, b, c, d, (float)b, (float)c);
    return (int64_t)r + 1;
}
#else
T1_NOINLINE T1 int64_t kn(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int8_t g, int16_t h) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * g + 19 * h;
}
T1_NOINLINE T1 int64_t ki(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int32_t g, uint32_t h) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * (int64_t)g + 19 * (int64_t)h;
}
int64_t (*volatile gpn)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int8_t, int16_t) = kn;
int64_t (*volatile gpi)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int32_t, uint32_t) = ki;
T1 int64_t n_direct(int64_t a, int64_t b, int64_t c, int64_t d) {
    return kn(a, b, c, d, 1, 2, (int8_t)(a + b), (int16_t)(c - d)) + 1;
}
T1 int64_t n_ptr(int64_t a, int64_t b, int64_t c, int64_t d) {
    return gpn(a, b, c, d, 1, 2, (int8_t)(a + b), (int16_t)(c - d)) + 1;
}
T1 int64_t n_ptr32(int64_t a, int64_t b, int64_t c, int64_t d) {
    return gpi(a, b, c, d, 1, 2, (int32_t)(a + b), (uint32_t)(c - d)) + 1;
}
#endif
