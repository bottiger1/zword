/* A value that feeds a join and is read again after it: the join is a lane
   of a packed register, the later read an XMM argument or result. */
#include <emmintrin.h>
#ifdef _MSC_VER
#define X __declspec(dllexport) __declspec(noinline)
#define N __declspec(noinline)
int _fltused = 0;
#else
#define X __attribute__((noinline, visibility("default")))
#define N __attribute__((noinline, noclone, visibility("hidden")))
#endif

volatile int calls;
volatile float seen;
volatile double seen_double;

struct body {
    float v[4], w[4];
    float x, y, z;
    int index;
};

N float take(float a) { calls++; seen = a; return a + 1.0f; }
N void take_double(double a) { calls++; seen_double = a; }

#define SUM _mm_add_ps(_mm_loadu_ps(s->v), _mm_loadu_ps(s->w))
#define LOWER(q) (_mm_cvtss_f32(q) < _mm_cvtss_f32(_mm_movehl_ps(q, q)))

/* The product goes to the call, the join to s->z. */
X void argument(struct body *s, float *o) {
    float k = o[0] * o[1], r = k;
    __m128 q = SUM;
    if (LOWER(q)) r = s->y;
    s->z = r;
    o[3] = take(k);
}

/* The result is 2, the join goes to s->z. */
X float constant_result(struct body *s) {
    float r = 2.0f;
    __m128 q = SUM;
    if (LOWER(q)) r = s->y;
    s->z = r;
    return 2.0f;
}

/* The result is the loaded value, the join goes to s->z. */
X float loaded_result(struct body *s) {
    float k = s->x, r = k;
    __m128 q = SUM;
    if (LOWER(q)) r = s->y;
    s->z = r;
    return k;
}

/* A double, by a call. */
X int argument_double(double *o) {
    __m128d q = _mm_add_pd(_mm_loadu_pd(o), _mm_loadu_pd(o + 2));
    double k = o[5] * 3.0, r = k;
    if (_mm_cvtsd_f64(q) > _mm_cvtsd_f64(_mm_unpackhi_pd(q, q))) r = o[6];
    o[7] = r;
    take_double(k);
    return 1;
}

/* The value a loop had before its last step is the result. */
X float before_last(struct body *s, float *o, int n) {
    __m128 q = _mm_mul_ps(_mm_loadu_ps(s->v), _mm_loadu_ps(s->w));
    float r = _mm_cvtss_f32(_mm_movehl_ps(q, q)), k = r;
    int i;
    for (i = 0; i < n; i++) {
        k = r;
        r = r * o[i] + 1.0f;
    }
    s->z = r;
    return k;
}
