// Vectors whose lanes are named more than once, and a `double` parameter
// moved into the high half of one.
#include <emmintrin.h>

#ifdef _MSC_VER
#define FN extern "C" __declspec(dllexport) __declspec(noinline)
extern "C" int _fltused = 0;
#else
#define FN extern "C" __attribute__((visibility("default"), noinline))
#endif

struct Two {
    int tag;
    double low, high;
    double a, b;
};

struct Row {
    int n[8];
    float a[8];
};

struct Quad {
    float x, y, z, w;
    float s[4];
};

FN void set_high(Two *p, double y) {
    p->low = p->a;
    p->high = y;
}

FN void scale_high(Two *p, int k, int m, double y) {
    p->low = p->a * 3.0;
    p->high = y;
    p->tag = m;
}

FN void add_high(Two *p, int k, double y) {
    p->low += p->a;
    p->high += y;
    p->tag = k;
}

// The sign of each lane: a compiler reads the vector lane by lane, or whole.
FN int signs(Row *p, int k) {
    __m128 v = _mm_castsi128_ps(_mm_setr_epi32(p->n[1], p->n[2], p->n[3], k));
    return _mm_movemask_ps(_mm_add_ps(v, _mm_loadu_ps(p->a)));
}

FN int sign_bits(Row *p, int k) {
    __m128i v = _mm_setr_epi32(p->n[1], p->n[2], p->n[3], k);
    return _mm_movemask_epi8(_mm_add_epi32(v, _mm_loadu_si128((__m128i *)&p->n[4])));
}

// Leaves the parameter in XMM0 on one way and a vector on the other.
FN void one_way(Quad *a, Quad *b, int k, float x, double y) {
    float s = b->z + x;
    float t = a->w - x;
    a->s[2] = s;
    a->s[3] = t;
    if (k & 1) {
        a->x = a->z;
        a->y = a->s[0];
        a->z = s - t;
        a->w = (float)k;
    }
}
