/* A scalar written over vector lanes no scalar code left: lanes a callee
 * wrote, lanes built from several values, writable data, a table of
 * vectors indexed at run time, a vector constant, a field far from its
 * pointer, a bitwise operation of two vectors, and constants, call results
 * or an argument put above the low lane. Also scalar code whose
 * upper lanes are not shown: a sign mask, and a plain float function a
 * caller hands a register with vector lanes above the argument. Built by
 * build.sh; see README.md. */
#include <emmintrin.h>
#ifdef _MSC_VER
#define X __declspec(dllexport)
#define N __declspec(noinline)
/* Linked with no C runtime, which defines this for code that uses floats. */
int _fltused;
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((noinline))
#endif

X void (*volatile xv_fill)(__m128 *);
X void (*volatile xv_hook)(void);

/* Packed: a slot a callee writes through its address. */
X __m128 xv_filled(float x)
{
    __m128 v;
    xv_fill(&v);
    return _mm_add_ss(v, _mm_set_ss(x));
}

/* Packed: four floats put together, then a scalar over them. */
X __m128 xv_parts(const float *p, float x, int k)
{
    float t[4];
    t[0] = p[0] * x;
    t[1] = p[1] + x;
    t[2] = p[2] - x;
    t[3] = p[3] * p[0];
    if (k)
        xv_hook();
    return _mm_add_ss(_mm_loadu_ps(t), _mm_set_ss(x));
}

/* Packed: writable data. */
static __m128 xv_saved;
X void xv_save(const __m128 *p) { xv_saved = *p; }
X __m128 xv_global(float x)
{
    return _mm_add_ss(xv_saved, _mm_set_ss(x));
}

/* Packed: a table of vectors indexed at run time. */
static const __m128 xv_rows[4] = {
    {1.0f, 2.0f, 3.0f, 4.0f}, {5.0f, 6.0f, 7.0f, 8.0f},
    {9.0f, 10.0f, 11.0f, 12.0f}, {13.0f, 14.0f, 15.0f, 16.0f}};
X __m128 xv_table(int i, float x)
{
    return _mm_add_ss(xv_rows[i & 3], _mm_set_ss(x));
}

/* Packed: one vector constant whose lanes are four floats. */
X __m128 xv_const(float x)
{
    return _mm_add_ss(_mm_setr_ps(1.5f, 2.5f, 3.5f, 4.5f), _mm_set_ss(x));
}

/* Packed: a field 64 KiB past a pointer. */
struct xv_big { char pad[0x10000]; __m128 v; };
X __m128 xv_far(const struct xv_big *s, float x)
{
    return _mm_add_ss(s->v, _mm_set_ss(x));
}

/* Packed: a bitwise operation of two vectors loaded through pointers. */
X __m128 xv_and(const __m128 *p, const __m128 *q, float x)
{
    return _mm_add_ss(_mm_and_ps(*p, *q), _mm_set_ss(x));
}

/* Packed: the low halves of two vectors interleaved. */
X __m128 xv_unpack(const float *p, const float *q, float x)
{
    return _mm_add_ss(_mm_unpacklo_ps(_mm_loadu_ps(p), _mm_loadu_ps(q)), _mm_set_ss(x));
}

/* Scalar: a sign mask over a float. */
X float xv_negate(float x)
{
    return -x * 3.0f;
}

/* Scalar: a plain float function. Its caller below hands it XMM0 with a
 * vector's lanes above the argument; no C code here can read them, and
 * they pass through to its result. */
X N float xv_twice(float x)
{
    return x * 2.0f;
}

X float xv_caller(const __m128 *p)
{
    return xv_twice(_mm_cvtss_f32(_mm_add_ps(*p, *p)));
}

/* Packed: constants put above the low lane. */
X __m128 xv_set_consts(float x)
{
    return _mm_set_ps(1.0f, 2.0f, 3.0f, x);
}

/* Packed: call results put into every lane. */
X float (*volatile xv_get)(void);
X __m128 xv_set_calls(void)
{
    return _mm_set_ps(xv_get(), xv_get(), xv_get(), xv_get());
}

/* Packed: an argument put into lane 1. */
X __m128 xv_set_entry(float a, float b)
{
    return _mm_set_ps(0.0f, 0.0f, b, a);
}
