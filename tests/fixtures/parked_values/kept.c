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
