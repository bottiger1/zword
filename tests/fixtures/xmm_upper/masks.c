/* masks.c: vectors whose low lane reads like a float, built by a 64-bit
 * load or by a bitwise operation with a repeated constant, and scalars
 * negated or made absolute with a mask. Each `xm_` vector function
 * returns a vector whose lanes above the low one are data; the `xs_`
 * functions return scalars. */
#include <immintrin.h>
#ifdef _MSC_VER
#include <math.h>
#define X __declspec(dllexport)
#define FABS fabsf
int _fltused;
#else
#define X __attribute__((visibility("default")))
#define FABS __builtin_fabsf
#endif

/* An `or` with 1.0f in every lane: lanes 1 to 3 are 1.0f. */
X __m128 xm_or1(float x) { return _mm_or_ps(_mm_set_ss(x), _mm_set1_ps(1.0f)); }

/* An `xor` with 2.0f in every lane, then a scalar add. */
X __m128 xm_xor2(float x, float y)
{
    return _mm_add_ss(_mm_xor_ps(_mm_set_ss(x), _mm_set1_ps(2.0f)), _mm_set_ss(y));
}

/* A 64-bit load through a pointer whose lane 1 an `and` keeps. */
X __m128 xm_and_q(const void *p, float x)
{
    const __m128 m = _mm_castsi128_ps(_mm_set_epi32(0, 0, -1, -1));
    return _mm_add_ss(_mm_and_ps(_mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)p)), m),
                      _mm_set_ss(x));
}

/* A 64-bit load through a pointer: lane 1 is the second float. */
X __m128 xm_q(const void *p, float x)
{
    return _mm_add_ss(_mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)p)), _mm_set_ss(x));
}

/* `_mm_loadl_pi`: lanes 0 and 1 from memory. */
X __m128 xm_lpi(const __m64 *p, float x)
{
    return _mm_add_ss(_mm_loadl_pi(_mm_setzero_ps(), p), _mm_set_ss(x));
}

/* Scalars: a negation and an absolute value by a mask. */
X float xs_neg(float x) { return -x + 1.0f; }
X double xs_negd(double x) { return -x * 2.0; }
X float xs_fabs(float x) { return FABS(x) * 3.0f; }
