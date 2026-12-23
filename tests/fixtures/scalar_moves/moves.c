/* Scalars that are only moved, scalars rounded to integers, and vectors of
 * read-only data. */
#include <emmintrin.h>
#ifdef _MSC_VER
int _fltused;
#define X __declspec(dllexport)
#define N __declspec(dllexport) __declspec(noinline)
#pragma section("_RDATA", read)
__declspec(allocate("_RDATA")) extern const __m128 scale = {0.5f, 2.0f, 4.0f, 8.0f};
#else
#define X __attribute__((visibility("default")))
#define N __attribute__((visibility("default"), noinline, noipa))
static const __m128 scale = {0.5f, 2.0f, 4.0f, 8.0f};
#endif
struct vec { float x, y, z; int n; };

/* Callees that leave a float, a double, or the low bits of an integer
 * vector in XMM0. */
N float fmem(const float *p) { return p[3]; }
N double dmem(const double *p) { return p[3]; }
N __m128i imem(const int *p) { return _mm_cvtsi32_si128(p[2]); }
N __m128i qmem(const __m128i *p) { return _mm_loadl_epi64(p); }
/* What they return is stored at once: MOVSS and MOVSD, MOVD and MOVQ. */
X void store_f(float *o, const float *p) { o[0] = fmem(p); }
X void store_d(double *o, const double *p) { o[0] = dmem(p); }
X void store_i(int *o, const int *p) { o[0] = _mm_cvtsi128_si32(imem(p)); }
X void store_q(long long *o, const __m128i *p) { o[0] = _mm_cvtsi128_si64(qmem(p)); }

/* CVTSS2SI and CVTSD2SI. */
X int round_f(float f) { return _mm_cvtss_si32(_mm_set_ss(f + f)); }
X long long round_fl(float f) { return _mm_cvtss_si64(_mm_set_ss(f + f)); }
X int round_d(double d) { return _mm_cvtsd_si32(_mm_set_sd(d + d)); }
X long long round_dl(double d) { return _mm_cvtsd_si64(_mm_set_sd(d + d)); }

/* A local with float and integer members, some only copied. */
N void sink(struct vec *v) { v->x += v->y * v->z; v->n++; }
X void local(struct vec *o, const float *p, float s) {
    struct vec v;
    v.x = p[0] + s;
    v.y = v.x;
    v.z = 0.0f;
    v.n = 0x3f800000;
    sink(&v);
    o->x = v.x * v.y;
    o->z = v.z + s;
    o->n = v.n + 1;
}

/* A vector of read-only data (`_RDATA` in the PE). */
X void scaled(float *o, const float *p) { _mm_storeu_ps(o, _mm_mul_ps(_mm_loadu_ps(p), scale)); }
