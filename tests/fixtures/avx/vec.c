/* Scalar and 128-bit AVX and FMA3 code: three-operand arithmetic,
 * conversions, fused multiply-adds with each sign, and packed intrinsics.
 * Built by build.sh; never run. */
/* No C library: skip the header that declares _mm_malloc. */
#define __MM_MALLOC_H
#include <immintrin.h>

double mul_add(double a, double b, double c) { return __builtin_fma(a, b, c); }

float mul_add_f(float a, float b, float c) { return __builtin_fmaf(a, b, c); }

double mul_sub(double a, double b, double c) { return __builtin_fma(a, b, -c); }

double neg_mul_add(double a, double b, double c) { return __builtin_fma(-a, b, c); }

double neg_mul_sub(double a, double b, double c) { return __builtin_fma(-a, b, -c); }

double poly(double x) { return __builtin_fma(__builtin_fma(__builtin_fma(2.0, x, 3.0), x, 4.0), x, 5.0); }

double scaled_diff(double a, double b, double c) { return a * b - c; }

double ratio(double a, double b, double c) { return (a - c) / (b - c); }

float narrow(double d, float bias) { return (float)d + bias; }

double widen_sum(float a, int i) { return (double)a + (double)i; }

double root(double a, double b) { return __builtin_sqrt(a * b); }

int truncate(double d) { return (int)d; }

double smaller(double a, double b) { return a < b ? a : b; }

__m128d add_pd(__m128d a, __m128d b) { return _mm_add_pd(a, b); }

__m128 mul_ps(__m128 a, __m128 b) { return _mm_mul_ps(a, b); }

__m128d fmadd_pd(__m128d a, __m128d b, __m128d c) { return _mm_fmadd_pd(a, b, c); }

__m128 fnmsub_ps(__m128 a, __m128 b, __m128 c) { return _mm_fnmsub_ps(a, b, c); }

__m128i add_epi32(__m128i a, __m128i b) { return _mm_add_epi32(a, b); }

__m128i xor_si128(__m128i a, __m128i b) { return _mm_xor_si128(a, b); }

double dot3(const double *a, const double *b) { return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]; }

void scale3(double *v, double s) {
    v[0] = v[0] * s;
    v[1] = v[1] * s;
    v[2] = v[2] * s;
}

#ifdef _WIN32
int entry(void) { return 1; }
#endif
