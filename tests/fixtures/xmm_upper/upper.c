/* What XMM0 holds above a returned low lane: lanes packed code made (a
 * vector result, shown whole) or lanes scalar code left (a float or
 * double result, the scalar shown with an assumption). Built by build.sh;
 * see README.md. */
#include <emmintrin.h>
#ifdef _MSC_VER
#define X __declspec(dllexport)
/* Linked with no C runtime, which defines this for code that uses floats. */
int _fltused;
#else
#define X __attribute__((visibility("default")))
#endif

/* Packed: the low lane of one vector over another. */
X __m128 xu_merge(const __m128 *p, const __m128 *q)
{
    return _mm_move_ss(_mm_mul_ps(*p, *p), _mm_add_ps(*q, *q));
}

/* Packed, stored rather than returned. */
X void xu_store(__m128 *out, const __m128 *p, const __m128 *q)
{
    *out = _mm_move_ss(_mm_mul_ps(*p, *p), _mm_add_ps(*q, *q));
}

/* Packed: an integer converted into the low lane of a product. */
X __m128 xu_convert(const __m128 *p, int k)
{
    return _mm_cvtsi32_ss(_mm_mul_ps(*p, *p), k);
}

/* Packed, double lanes. */
X __m128d xu_merge_double(const __m128d *p, const __m128d *q)
{
    return _mm_move_sd(_mm_mul_pd(*p, *p), _mm_add_pd(*q, *q));
}

/* A float taken from lane 1. */
X float xu_lane(const __m128 *p, const __m128 *q)
{
    __m128 c = _mm_move_ss(_mm_mul_ps(*p, *p), _mm_add_ps(*q, *q));
    return _mm_cvtss_f32(_mm_shuffle_ps(c, c, 0x55));
}

/* Scalar: a double narrowed to a float. */
X float xu_narrow(double d)
{
    return (float)(d * 0.5);
}

/* Scalar: a product of what a call returned. */
X float xu_after_call(float (*f)(float), float x)
{
    return f(x) * 3.0f;
}
