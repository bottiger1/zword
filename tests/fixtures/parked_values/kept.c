/* A number in an array, a pointer to the element after it kept where the code
   does not name the place it is read back from, and a store one element below
   that pointer: into the number (build.sh). */
#include <emmintrin.h>
#ifdef _MSC_VER
#define API __declspec(dllexport) __declspec(noinline)
#else
#define API __attribute__((visibility("default"), noinline))
#endif

int *volatile kept;
struct two {
    int *a, *b;
};

/* The seventh argument is on the stack. */
API void keep(int a, int b, int c, int d, int e, int f, int *p) {
    kept = p + (a + b + c + d + e + f) * 0;
}

API int argument(int k, int j) {
    int a[4];
    a[2] = k;
    keep(k, j, 1, 2, 3, 4, &a[2]);
    a[1] = k * 3;
    kept[-1] = j;
    return a[1] + 7;
}

/* The number is read before the store, and used after it. */
API int before(int k, int j) {
    int a[4];
    a[1] = j * 5;
    a[2] = k;
    keep(k, j, 1, 2, 3, 4, &a[2]);
    return a[1] + (kept[-1] = j);
}

/* The upper half of a copy of 16 bytes. */
API int half(int k, int j) {
    int a[4];
    a[2] = k;
    a[3] = j;
    struct two p = {&a[3], &a[2]}, q;
    _mm_storeu_si128((__m128i *)&q, _mm_loadu_si128((__m128i *)&p));
    a[1] = k * 3;
    q.b[-1] = j;
    return a[1] + 7;
}

/* MSVC copies the structure with `rep movsb` where it does not optimise. */
API int copied(int k, int j) {
    int a[4];
    a[2] = k;
    struct two p = {&a[2], &a[3]}, q;
    q = p;
    a[1] = k * 3;
    q.a[-1] = j;
    return a[1] + 7;
}

/* The pointer is stepped down where it is kept, before the store. */
API int stepped(int k, int j) {
    int a[4];
    a[2] = k;
    a[3] = j;
    struct two p = {&a[3], &a[2]}, q;
    _mm_storeu_si128((__m128i *)&q, _mm_loadu_si128((__m128i *)&p));
    a[1] = k * 3;
    *--q.b = j;
    return a[1] + 7;
}

/* The same in a variable of its own, twice. */
API int twice(int k, int j) {
    int a[4];
    a[2] = k;
    __m128i v = _mm_set_epi64x((long long)&a[2], j);
    int *p = (int *)_mm_cvtsi128_si64(_mm_unpackhi_epi64(v, v));
    a[0] = k * 5;
    a[1] = k * 3;
    *--p = j;
    *--p = k - j;
    return a[0] * 11 + a[1] + 7;
}

/* A loop steps it down as far as another pointer says. */
API int walked(int k, int j) {
    int a[4];
    a[2] = k;
    __m128i v = _mm_set_epi64x((long long)&a[2], j);
    int *p = (int *)_mm_cvtsi128_si64(_mm_unpackhi_epi64(v, v));
    int *end = p - 2;
    a[0] = k * 5;
    a[1] = k * 3;
    while (p != end)
        *--p = j;
    return a[0] * 11 + a[1] + 7;
}

/* Moved down by an amount only the caller knows. */
API int back(int k, int j) {
    int a[4];
    a[2] = k;
    __m128i v = _mm_set_epi64x((long long)&a[2], j);
    int *p = (int *)_mm_cvtsi128_si64(_mm_unpackhi_epi64(v, v));
    a[0] = k * 5;
    a[1] = k * 3;
    p[-(j & 1) - 1] = j;
    return a[0] * 11 + a[1] + 7;
}

/* Two pointers stepped down by one vector subtraction. */
API int paired(int k, int j) {
    int a[4];
    a[2] = k;
    a[3] = j;
    __m128i v = _mm_set_epi64x((long long)&a[3], (long long)&a[2]);
    struct two p;
    _mm_storeu_si128((__m128i *)&p, _mm_sub_epi64(v, _mm_set_epi64x(12, 4)));
    a[0] = k * 5;
    a[1] = k * 3;
    *p.a = j;
    *p.b = k - j;
    return a[0] * 11 + a[1] + 7;
}
