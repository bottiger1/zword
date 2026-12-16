// Records over 16 bytes: one holding an __m256 comes back in YMM0 with
// AVX, one of three longs in memory, its address in RDI. Synthetic names
// only.
#include <immintrin.h>
#define NI __attribute__((noinline, visibility("default")))
struct Lane {
    __m256 v;
};
struct Triple {
    long a, b, c;
};
int seen_first, seen_second;
NI Lane make_lane(int p, int q, float f) {
    seen_first = p;
    seen_second = q;
    Lane l;
    l.v = _mm256_set1_ps(f);
    return l;
}
NI Triple make_triple(int p, int q) {
    seen_first = p;
    seen_second = q;
    Triple t;
    t.a = p;
    t.b = q;
    t.c = 0;
    return t;
}
