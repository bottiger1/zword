/* Packed SSE, SSE2 and SSE3 floating-point arithmetic, compare masks and
   approximations, compiled for the sse_packed fixture (see README.md):
   intrinsics, and loops the compiler vectorises. */

/* No C library: skip the header that declares _mm_malloc. */
#define __MM_MALLOC_H
#include <pmmintrin.h>

__m128 add4(__m128 a, __m128 b) { return _mm_add_ps(a, b); }
__m128 sub4(__m128 a, __m128 b) { return _mm_sub_ps(a, b); }
__m128d mul2(__m128d a, __m128d b) { return _mm_mul_pd(a, b); }
__m128 clamp4(__m128 x, __m128 low, __m128 high) {
    return _mm_min_ps(_mm_max_ps(x, low), high);
}
__m128 root_of_ratio(__m128 a, __m128 b) { return _mm_sqrt_ps(_mm_div_ps(a, b)); }
__m128 inverse_root4(__m128 a) { return _mm_rsqrt_ps(a); }
__m128 inverse4(__m128 a) { return _mm_rcp_ps(a); }
float inverse_root(float x) { return _mm_cvtss_f32(_mm_rsqrt_ss(_mm_set_ss(x))); }
__m128 select_less(__m128 a, __m128 b) {
    __m128 mask = _mm_cmplt_ps(a, b);
    return _mm_or_ps(_mm_and_ps(mask, a), _mm_andnot_ps(mask, b));
}
__m128d unordered2(__m128d a, __m128d b) { return _mm_cmpunord_pd(a, b); }
__m128 not_less_scalar(__m128 a, __m128 b) { return _mm_cmpnlt_ss(a, b); }
__m128 pair_sums(__m128 a, __m128 b) { return _mm_hadd_ps(a, b); }
__m128d alternate(__m128d a, __m128d b) { return _mm_addsub_pd(a, b); }

void add_arrays(float *out, const float *a, const float *b) {
    _mm_storeu_ps(out, _mm_add_ps(_mm_loadu_ps(a), _mm_loadu_ps(b)));
}

void scale(float *v, float by, int n) {
    for (int i = 0; i < n; i++)
        v[i] *= by;
}

void axpy(double *y, const double *x, double a, int n) {
    for (int i = 0; i < n; i++)
        y[i] += a * x[i];
}

float low_product(__m128 a, __m128 b) { return _mm_cvtss_f32(_mm_mul_ps(a, b)); }

__m128 from_ints(__m128i i) { return _mm_cvtepi32_ps(i); }
__m128i to_ints(__m128 f) { return _mm_cvttps_epi32(f); }

int entry(void) { return 0; }
