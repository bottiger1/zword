/* Complements and constants over lanes known to be zero, and returns that
 * disagree, under a float lane. Built by build.sh; see README.md. */
#include <emmintrin.h>
#ifdef _MSC_VER
#define X __declspec(dllexport) __declspec(noinline)
#define AL __declspec(align(16))
int _fltused;
#else
#define X __attribute__((visibility("default"), noinline))
#define AL __attribute__((aligned(16)))
#endif
static const AL unsigned xn_ones[4] = {0xffffffffu, 0xffffffffu, 0xffffffffu, 0xffffffffu};
static const AL unsigned xn_hi3[4] = {0u, 0xffffffffu, 0xffffffffu, 0xffffffffu};
#define ONES _mm_castsi128_ps(_mm_set1_epi32(-1))
#define ONESM _mm_load_ps((const float *)xn_ones)

/* ~{x,0,0,0}: lanes 1 to 3 are all ones. */
X __m128 xn_not(float x) { return _mm_xor_ps(_mm_set_ss(x), ONES); }
X __m128 xn_notm(float x) { return _mm_xor_ps(_mm_set_ss(x), ONESM); }
X __m128 xn_notl(const float *p) { return _mm_xor_ps(_mm_load_ss(p), ONES); }
X __m128 xn_andn(float x) { return _mm_andnot_ps(_mm_set_ss(x), ONES); }
/* The low lane kept, lanes 1 to 3 flipped from zero. */
X __m128 xn_hi(float x) { return _mm_xor_ps(_mm_set_ss(x), _mm_load_ps((const float *)xn_hi3)); }
/* A complement, then a scalar operation on lane 0. */
X __m128 xn_not_add(const float *p, float y)
{
    return _mm_add_ss(_mm_xor_ps(_mm_load_ss(p), ONES), _mm_set_ss(y));
}
X __m128 xn_not_sqrt(float x) { return _mm_sqrt_ss(_mm_xor_ps(_mm_set_ss(x), ONESM)); }
X __m128 xn_not_mul(float x, float y)
{
    return _mm_mul_ss(_mm_xor_ps(_mm_set_ss(x), ONESM), _mm_set_ss(y));
}
X __m128 xn_noti(int i)
{
    return _mm_castsi128_ps(_mm_xor_si128(_mm_cvtsi32_si128(i), _mm_set1_epi32(-1)));
}
/* Scalars in source: selects built with cmpss and andps, andnps, orps. */
X float xn_sel(float a, float b, float c) { return a < b ? c : a; }
X float xn_clamp(float x, float lo, float hi) { return x < lo ? lo : (x > hi ? hi : x); }
/* Two returns: a loaded vector, and a scalar operation on the entry
 * vector. */
X __m128 xn_mix(__m128 a, const float *p, int c)
{
    if (c)
        return _mm_loadu_ps(p);
    return _mm_add_ss(a, a);
}
X __m128 xn_mix2(__m128 a, const void *p, int c)
{
    if (c)
        return _mm_add_ss(_mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)p)), a);
    return _mm_mul_ss(a, a);
}
