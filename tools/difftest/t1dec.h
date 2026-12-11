/* Included by every compiled text unit, after zr_runtime.h and zword.h
 * (include/zword.h gives the fixed-width types, the entry-register
 * variables and the intrinsic families). This adds what the differential
 * runner needs: the bit casts zword prints, the results of the last call,
 * and the conversions of call arguments to register bits. */
#ifndef T1DEC_H
#define T1DEC_H

#define __MM_MALLOC_H 1
#define _MM_MALLOC_H_INCLUDED 1
#include <immintrin.h>

/* The size type of library prototypes the text declares variables with
 * (`size_t Size` before a memset); the compiler's own, so a header that
 * also defines it agrees. */
typedef __SIZE_TYPE__ size_t;

/* An effect's `&reg=var` result: the register's bits given to the
 * variable, which may be of a vector type (`&xmm3=v8` with `__m128d v8`). */
#define T1_RESULT(var, bits) \
    ((var) = _Generic((var), __m128d: (__m128d)(zw_u128)(bits), __m128: (__m128)(zw_u128)(bits), \
                      __m128i: (__m128i)(zw_u128)(bits), default: (bits)))

extern int t1_unclaimed;
extern unsigned long long t1_last_rax, t1_last_rdx;
extern unsigned __int128 t1_last_xmm0, t1_last_xmm1;
unsigned long long t1_sysv_ficall(unsigned long long target, unsigned long long ni,
                                  const unsigned long long *a, unsigned long long nf,
                                  const unsigned long long *f);

#define islessgreater __builtin_islessgreater
#define isunordered __builtin_isunordered
#define isless __builtin_isless
#define islessequal __builtin_islessequal
#define isgreater __builtin_isgreater
#define isgreaterequal __builtin_isgreaterequal
#define isnan __builtin_isnan
#define isinf __builtin_isinf
#define signbit __builtin_signbit
#define fabs __builtin_fabs
#define fabsf __builtin_fabsf
#define sqrt __builtin_sqrt
#define sqrtf __builtin_sqrtf
#define copysign __builtin_copysign
#define copysignf __builtin_copysignf
#define floor __builtin_floor
#define floorf __builtin_floorf
#define ceil __builtin_ceil
#define ceilf __builtin_ceilf
#define trunc __builtin_trunc
#define truncf __builtin_truncf
#define round __builtin_round
#define roundf __builtin_roundf
#define rint __builtin_rint
#define rintf __builtin_rintf
#define nearbyint __builtin_nearbyint
#define nearbyintf __builtin_nearbyintf
#define roundeven __builtin_roundeven
#define roundevenf __builtin_roundevenf
#define fmin __builtin_fmin
#define fminf __builtin_fminf
#define fmax __builtin_fmax
#define fmaxf __builtin_fmaxf
#define fma __builtin_fma
#define fmaf __builtin_fmaf

static inline uint32_t __float_bits(float f) {
    uint32_t b;
    memcpy(&b, &f, 4);
    return b;
}
static inline uint64_t __double_bits(double d) {
    uint64_t b;
    memcpy(&b, &d, 8);
    return b;
}
static inline float __float_from_bits(uint32_t b) {
    float f;
    memcpy(&f, &b, 4);
    return f;
}
static inline double __double_from_bits(uint64_t b) {
    double d;
    memcpy(&d, &b, 8);
    return d;
}

#define __result_rax() ((uint64_t)t1_last_rax)
#define __result_xmm0() ((uint128_t)t1_last_xmm0)
/* The second register of a callee's two-register result: known only after
 * a callee whose prototype returns one (`callee_shim`). */
extern int t1_pair_known;
#define __result_rdx() (t1_pair_known ? (uint64_t)t1_last_rdx : (zr_stop("result of rdx"), (uint64_t)0))
#define __result_xmm1() (t1_pair_known ? (uint128_t)t1_last_xmm1 : (zr_stop("result of xmm1"), (uint128_t)0))

/* A value as the bits a register holds: its bytes, an integer of a signed
 * C type sign-extended (C's conversion to a wider argument). */
#define T1_SIGNED(x) _Generic((x), signed char: 1, short: 1, int: 1, long: 1, long long: 1, __int128: 1, default: 0)
#define T1_BITS(x) ({ __auto_type t1_v_ = (x); t1_bits(&t1_v_, sizeof t1_v_, T1_SIGNED(t1_v_)); })
static inline uint128_t t1_bits(const void *p, unsigned long n, int is_signed) {
    uint128_t r = 0;
    if (n > 16) n = 16;
    memcpy(&r, p, n);
    if (is_signed && n < 16 && ((r >> (8 * n - 1)) & 1)) r |= ~(uint128_t)0 << (8 * n);
    return r;
}
static inline float t1_as_float(uint128_t b) { return __float_from_bits((uint32_t)b); }
static inline double t1_as_double(uint128_t b) { return __double_from_bits((uint64_t)b); }
static inline uint128_t t1_from_float(float f) { return (uint128_t)__float_bits(f); }
static inline uint128_t t1_from_double(double d) { return (uint128_t)__double_bits(d); }

/* Register contents at entry that no argument sets: fixed patterns, so a
 * text that reads one where the code does not gets an implausible value. */
#define T1_PATTERN(i) (0x5a5a000000005a00ULL + ((uint64_t)(i) << 32) + (uint64_t)(i))
static inline void t1_enter_patterns(void) {
    for (int i = 0; i < 32; i++) zr_entry.gpr[i] = T1_PATTERN(i);
}
static inline uint128_t t1_xmm_pattern(int i) {
    return ((uint128_t)T1_PATTERN(100 + i) << 64) | T1_PATTERN(200 + i);
}
/* Upper bits a caller leaves in an argument register of a narrower
 * argument: the ABIs leave them unspecified. */
#define T1_UPPER32 0xa5a5a5a500000000ULL
#define T1_UPPER_XMM_F (((uint128_t)0xc3c3c3c3c3c3c3c3ULL << 64) | 0xc3c3c3c300000000ULL)
#define T1_UPPER_XMM_D ((uint128_t)0xc3c3c3c3c3c3c3c3ULL << 64)

/* A returned lane marked float or double: the bits of a floating-point
 * value, an integer value as it is. */
#define T1_LANE(x) _Generic((x), float: (uint128_t)__float_bits((float)(x)), \
                            double: (uint128_t)__double_bits((double)(x)), default: (x))

#endif
