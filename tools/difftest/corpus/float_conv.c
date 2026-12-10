/* Floating-point conversions and arithmetic whose results depend on NaN,
 * signed zero, infinities, rounding and range. Every float-to-integer
 * conversion is guarded so that it is defined for all inputs (NaN fails
 * every guard). */
#include "t1corpus.h"

T1 double fv_widen(float a) { return a; }
T1 float fv_narrow(double a) { return (float)a; }
T1 double fv_from_i32(int32_t a) { return a; }
T1 float fv_from_i32_f(int32_t a) { return (float)a; }
T1 double fv_from_u32(uint32_t a) { return a; }
T1 double fv_from_i64(int64_t a) { return (double)a; }
T1 double fv_from_u64(uint64_t a) { return (double)a; }
T1 float fv_from_u64_f(uint64_t a) { return (float)a; }
T1 float fv_from_i8(int8_t a) { return a; }
T1 double fv_from_u16(uint16_t a) { return a; }

T1 int32_t fv_to_i32(double a) {
    if (!(a > -2147483649.0 && a < 2147483648.0)) return 0x7eadbeef;
    return (int32_t)a;
}
T1 int32_t fv_to_i32_f(float a) {
    if (!(a >= -2147483648.0f && a < 2147483648.0f)) return -5;
    return (int32_t)a;
}
T1 uint32_t fv_to_u32(double a) {
    if (!(a > -1.0 && a < 4294967296.0)) return 77;
    return (uint32_t)a;
}
T1 int64_t fv_to_i64(double a) {
    if (!(a >= -9223372036854775808.0 && a < 9223372036854775808.0)) return 1;
    return (int64_t)a;
}
T1 uint64_t fv_to_u64(double a) {
    if (!(a > -1.0 && a < 18446744073709551616.0)) return 3;
    return (uint64_t)a;
}
T1 uint64_t fv_to_u64_f(float a) {
    if (!(a > -1.0f && a < 18446744073709551616.0f)) return 4;
    return (uint64_t)a;
}
T1 int16_t fv_to_i16(float a) {
    if (!(a > -32769.0f && a < 32768.0f)) return 9;
    return (int16_t)a;
}
T1 uint8_t fv_to_u8(double a) {
    if (!(a > -1.0 && a < 256.0)) return 200;
    return (uint8_t)a;
}

/* Signed zero: x + 0.0 is not x for -0.0; 0.0 - x is not -x. */
T1 double fv_plus_zero(double a) { return a + 0.0; }
T1 double fv_minus_zero(double a) { return a - 0.0; }
T1 double fv_zero_minus(double a) { return 0.0 - a; }
T1 double fv_negate(double a) { return -a; }
T1 float fv_negate_f(float a) { return -a; }
T1 double fv_times_minus_one(double a) { return a * -1.0; }
T1 float fv_abs_f(float a) { return __builtin_fabsf(a); }
T1 double fv_abs(double a) { return __builtin_fabs(a); }
T1 double fv_copysign(double a, double b) { return __builtin_copysign(a, b); }
T1 double fv_sqrt(double a) { return __builtin_sqrt(a); }
T1 float fv_sqrt_f(float a) { return __builtin_sqrtf(a); }

T1 double fv_arith(double a, double b) { return (a + b) * (a - b) / 3.0; }
T1 float fv_arith_f(float a, float b) { return a * b - a / 4.0f + b; }
T1 double fv_div(double a, double b) { return a / b; }
T1 float fv_mixed(float a, double b, int32_t c) { return (float)(a * b + c); }
T1 double fv_sum4(double a, double b, double c, double d) { return ((a + b) + c) + d; }
T1 double fv_poly(double x) { return ((2.0 * x - 3.0) * x + 0.25) * x - 1.0; }
T1 double fv_recip(double x) { return 1.0 / x; }
T1 float fv_half(float x) { return x * 0.5f; }
T1 double fv_third(double x) { return x / 3.0; }

/* Bits of a float through memory. */
T1 uint32_t fv_bits_f(float a) {
    uint32_t u;
    __builtin_memcpy(&u, &a, 4);
    return u;
}
T1 uint64_t fv_bits_d(double a) {
    uint64_t u;
    __builtin_memcpy(&u, &a, 8);
    return u;
}
T1 float fv_from_bits(uint32_t u) {
    float f;
    __builtin_memcpy(&f, &u, 4);
    return f;
}
T1 int32_t fv_sign_bit(double a) {
    uint64_t u;
    __builtin_memcpy(&u, &a, 8);
    return (int32_t)(u >> 63);
}
T1 int32_t fv_is_nan(double a) { return __builtin_isnan(a); }
T1 int32_t fv_is_inf_f(float a) { return __builtin_isinf(a); }
T1 int32_t fv_signbit_f(float a) { return __builtin_signbit(a) != 0; }

/* Rounding helpers that lower to instructions on x86-64 (SSE4.1 needs
 * -msse4.1; these stay plain SSE2 sequences or library-free code). */
T1 double fv_trunc_manual(double a) {
    if (!(a > -4503599627370496.0 && a < 4503599627370496.0)) return a;
    return (double)(int64_t)a;
}
T1 int32_t fv_round_half_up(double a) {
    if (!(a > -1.0e9 && a < 1.0e9)) return 0;
    double r = a + 0.5;
    int32_t i = (int32_t)r;
    return (double)i > r ? i - 1 : i;
}
