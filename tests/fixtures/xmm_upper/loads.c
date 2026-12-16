/* Wide loads under a returned low lane: a vector a compiler keeps in a
 * stack slot across a call, and vector data loaded through a pointer.
 * Built by build.sh; see README.md. */
#include <emmintrin.h>
#ifdef _MSC_VER
#define X __declspec(dllexport)
/* Linked with no C runtime, which defines this for code that uses floats. */
int _fltused;
#else
#define X __attribute__((visibility("default")))
#endif

X void (*volatile xl_hook)(void);

/* Packed: a product kept across a call, then a low lane over it. */
X __m128 xl_spill(const __m128 *p, const __m128 *q)
{
    __m128 a = _mm_mul_ps(*p, *p);
    xl_hook();
    return _mm_move_ss(a, _mm_add_ps(*q, *q));
}

/* Packed: a low lane over vector data loaded through a pointer. */
X __m128 xl_loadu(const float *p, const __m128 *q)
{
    return _mm_move_ss(_mm_loadu_ps(p), _mm_add_ps(*q, *q));
}

/* Scalar: a float from a constant pool, after a call. */
X float xl_pool(float (*f)(float), float x)
{
    return f(x) * 3.0f + 0.5f;
}
