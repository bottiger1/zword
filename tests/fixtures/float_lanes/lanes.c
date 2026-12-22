/* Vectors of three and four floats that compilers keep in one XMM register,
   and packed code that is no such vector. See README.md. */
#include <emmintrin.h>
typedef unsigned int u32;
#ifdef _MSC_VER
#define API __declspec(dllexport) __declspec(noinline)
#define KEEP __declspec(noinline)
int _fltused = 0;
#else
#define API __attribute__((visibility("default"), noinline))
#define KEEP __attribute__((noinline, noclone, visibility("hidden")))
#endif

struct vec3 { float x, y, z; };
struct tagged { float x, y, z; u32 tag; };

volatile int ticks;

/* x*x' + y*y' + z*z' of two registers, by shuffles. */
API float dot3(const float *a, const float *b) {
    __m128 p = _mm_mul_ps(_mm_loadu_ps(a), _mm_loadu_ps(b));
    __m128 y = _mm_shuffle_ps(p, p, _MM_SHUFFLE(1, 1, 1, 1));
    __m128 z = _mm_movehl_ps(p, p);
    return _mm_cvtss_f32(_mm_add_ss(_mm_add_ss(p, y), z));
}

/* The three lanes stored one by one. */
API void along(struct vec3 *out, const float *from, const float *by, float t) {
    __m128 v = _mm_add_ps(_mm_loadu_ps(from), _mm_mul_ps(_mm_loadu_ps(by), _mm_set1_ps(t)));
    _mm_store_ss(&out->x, v);
    _mm_store_ss(&out->y, _mm_shuffle_ps(v, v, _MM_SHUFFLE(1, 1, 1, 1)));
    _mm_store_ss(&out->z, _mm_movehl_ps(v, v));
}

/* The sign of each lane, by the sign mask, and its absolute value. */
API void mirror(struct vec3 *out, const float *v) {
    __m128 n = _mm_xor_ps(_mm_loadu_ps(v), _mm_set1_ps(-0.0f));
    __m128 a = _mm_and_ps(_mm_loadu_ps(v), _mm_castsi128_ps(_mm_set1_epi32(0x7fffffff)));
    _mm_store_ss(&out->x, n);
    _mm_store_ss(&out->y, _mm_shuffle_ps(a, a, _MM_SHUFFLE(1, 1, 1, 1)));
    _mm_store_ss(&out->z, _mm_movehl_ps(n, n));
}

/* The larger of two lanes by a compare mask: b where a is a NaN. */
API void larger(struct vec3 *out, const float *a, const float *b) {
    __m128 x = _mm_loadu_ps(a), y = _mm_loadu_ps(b), m = _mm_cmpgt_ps(x, y);
    __m128 v = _mm_or_ps(_mm_and_ps(m, x), _mm_andnot_ps(m, y));
    _mm_store_ss(&out->x, v);
    _mm_store_ss(&out->y, _mm_shuffle_ps(v, v, _MM_SHUFFLE(1, 1, 1, 1)));
    _mm_store_ss(&out->z, _mm_movehl_ps(v, v));
}

/* Two floats widened together. */
API void widen(double *out, const float *v) {
    __m128d d = _mm_cvtps_pd(_mm_loadu_ps(v));
    out[0] = _mm_cvtsd_f64(d) * 0.5;
    out[1] = _mm_cvtsd_f64(_mm_unpackhi_pd(d, d));
}

/* The fourth lane is an integer: it moves as one. */
API void retag(struct tagged *out, const struct tagged *in, u32 more) {
    __m128i v = _mm_loadu_si128((const __m128i *)in);
    out->x = _mm_cvtss_f32(_mm_castsi128_ps(v)) + 1.0f;
    out->tag = (u32)_mm_cvtsi128_si32(_mm_srli_si128(v, 12)) + more;
}

/* A lane of integers that nothing computes with as a number. */
API u32 fields(const u32 *v) {
    __m128i m = _mm_and_si128(_mm_loadu_si128((const __m128i *)v), _mm_set1_epi32(0x7f800000));
    return (u32)_mm_cvtsi128_si32(m) + (u32)_mm_cvtsi128_si32(_mm_srli_si128(m, 4));
}

/* All four lanes, in and out: vector code. */
API void blend(float *out, const float *a, const float *b) {
    _mm_storeu_ps(out, _mm_add_ps(_mm_mul_ps(_mm_loadu_ps(a), _mm_set1_ps(0.25f)), _mm_loadu_ps(b)));
}

/* A loop over an array of vectors stays one. */
API void fill(float *out, const float *a, int n) {
    int i;
    for (i = 0; i < n; i += 4)
        _mm_storeu_ps(out + i, _mm_mul_ps(_mm_loadu_ps(a + i), _mm_setr_ps(1.0f, 2.0f, 3.0f, 4.0f)));
}

/* A lane is read and the whole register returned: it stays whole. */
API __m128 both(float *out, const float *a, const float *b) {
    __m128 s = _mm_add_ps(_mm_loadu_ps(a), _mm_loadu_ps(b));
    _mm_store_ss(out, _mm_movehl_ps(s, s));
    return s;
}

/* The lanes come from memory before a store that may change it. */
API void order(float *v, const float *k) {
    __m128 a = _mm_loadu_ps(v);
    v[0] = k[0];
    v[2] = _mm_cvtss_f32(_mm_mul_ss(_mm_movehl_ps(a, a), a));
}

/* A function of the image that leaves a float, and its callers. */
KEEP float half(float x) { ticks++; return x * 0.5f; }
API void halves(float *out, const float *in) { out[1] = half(in[0]) + in[1]; }

/* One caller reads the register whole. */
KEEP __m128 pair(float x) { ticks++; return _mm_setr_ps(x, 1.0f, x, 2.0f); }
API void whole_pair(float *out) { _mm_storeu_ps(out, pair(out[1])); }
API void low_pair(float *out) { out[0] = _mm_cvtss_f32(pair(out[1])) + 1.0f; }

/* A call through a pointer: a likely float, no proof. */
API void through(float *out, float (*f)(float)) { out[1] = f(out[0]) + 1.0f; }
