// Lanes gathered into one vector: from single numbers, from pairs moved
// eight bytes at a time, from other vectors and from zeros. Every function
// computes with the whole vector, so that all four lanes count.
#include <emmintrin.h>

#ifdef _MSC_VER
#define FN extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define FN extern "C" __attribute__((noinline))
#endif

struct Pair {
    float x, y;
};

struct Body {
    float w;
    int count;
    Pair at;
    __m128 speed;
    long long ends[2];
};

FN __m128 four(const float *p, __m128 k) {
    return _mm_mul_ps(_mm_setr_ps(p[3], p[0], p[2], p[5]), k);
}

FN __m128 three(const float *p, __m128 k) {
    return _mm_mul_ps(_mm_setr_ps(p[3], p[0], p[2], 0.0f), k);
}

FN __m128 minus_zero(const float *p, __m128 k) {
    return _mm_add_ps(_mm_setr_ps(p[3], -0.0f, p[2], p[4]), k);
}

FN __m128i ints(const int *p, __m128i k) {
    return _mm_add_epi32(_mm_setr_epi32(p[3], p[0], p[2], p[5]), k);
}

FN __m128i one_int(const int *p, __m128i k) {
    return _mm_add_epi32(_mm_set1_epi32(p[1]), k);
}

FN __m128i halves(const long long *p, long long high, __m128i k) {
    return _mm_add_epi64(_mm_set_epi64x(high, p[1]), k);
}

FN __m128d doubles(const double *p, __m128d k) {
    return _mm_mul_pd(_mm_setr_pd(p[4], p[1]), k);
}

FN __m128 woven(const Body *a, const Body *b, __m128 k) {
    __m128 x = _mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)&a->at));
    __m128 y = _mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)&b->at));
    return _mm_mul_ps(_mm_unpacklo_ps(x, y), k);
}

FN __m128 joined(const Body *a, const Body *b, __m128 k) {
    __m128 x = _mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)&a->at));
    __m128 y = _mm_castsi128_ps(_mm_loadl_epi64((const __m128i *)&b->at));
    return _mm_mul_ps(_mm_movelh_ps(x, y), k);
}

FN __m128 low_first(const Body *a, __m128 v, __m128 k) {
    return _mm_mul_ps(_mm_move_ss(v, _mm_load_ss(&a->w)), k);
}

FN __m128 three_sources(const Body *a, __m128 v, __m128 u, __m128 k) {
    __m128 x = _mm_unpacklo_ps(v, _mm_load_ss(&a->w));
    return _mm_mul_ps(_mm_shuffle_ps(x, u, _MM_SHUFFLE(3, 1, 1, 0)), k);
}

FN __m128 scaled(const Body *a, __m128 k) {
    __m128 v = _mm_mul_ps(a->speed, k);
    __m128 x = _mm_shuffle_ps(v, v, _MM_SHUFFLE(0, 0, 0, 0));
    __m128 y = _mm_shuffle_ps(v, v, _MM_SHUFFLE(3, 2, 2, 2));
    return _mm_add_ps(_mm_mul_ps(x, k), y);
}

// The low lane alone changes.
FN __m128 one_step(__m128 v, const float *p, __m128 k) {
    return _mm_add_ps(_mm_add_ss(v, _mm_load_ss(p)), k);
}

// Moved by six bytes: no whole lanes.
FN __m128i off_lanes(__m128i v, const int *p, __m128i k) {
    return _mm_add_epi32(_mm_or_si128(_mm_slli_si128(v, 6), _mm_cvtsi32_si128(p[1])), k);
}

FN Pair pair_sum(Pair a, Pair b, float s) {
    Pair r = {(a.x + b.y) * s, (a.y - b.x) * s};
    return r;
}

FN void fill(Body *a, float x, float y, int n) {
    for (int i = 0; i < n; i++) {
        _mm_storeu_ps(&a[i].w, _mm_add_ps(_mm_setr_ps(x, y, x, y), _mm_loadu_ps(&a[i].w)));
    }
}
