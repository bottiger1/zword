/* Variables GCC 13 keeps in the frame without optimisation, above an array
   whose address a call takes (build.sh): they may be parts of the object
   there. */
#include <emmintrin.h>
#include <stdint.h>
#define API __attribute__((visibility("default"), noinline))

typedef void (*fill_fn)(uint64_t *);

/* Nothing between the stores of the four numbers and their loads writes. */
API uint64_t mixed(const uint64_t *p, fill_fn fill) {
    uint64_t pad[2];
    fill(pad);
    uint64_t a = p[0], b = p[1], c = p[2], d = p[3];
    return (a ^ c) * (b + d) + (a ^ d) * (b + c) + pad[0];
}

/* The second call may write past the array. */
API uint64_t called(const uint64_t *p, fill_fn fill) {
    uint64_t pad[2];
    fill(pad);
    uint64_t a = p[0];
    fill(pad);
    return a * 3 + pad[1];
}

/* The array is written through an index between. */
API uint64_t stepped(const uint64_t *p, fill_fn fill, uint32_t at) {
    uint64_t pad[4];
    fill(pad);
    pad[2] = p[1];
    pad[at & 3] = p[0];
    return pad[2] * 3;
}

/* Not defined: what it takes is known from the calls alone. */
extern __attribute__((visibility("default"))) void take(float *, float, float);

/* The second number is loaded from the variable the call is handed. */
API __attribute__((optimize("O2"))) int handed(float *p) {
    volatile float held = p[2];
    float v = p[6];
    float q = held;
    held = v;
    take((float *)&held, v, q);
    p[1] = held;
    return 7;
}

/* What `keep`, which is not defined here, is given at the end. */
__attribute__((visibility("default"))) uint64_t *volatile given;
extern __attribute__((visibility("default"))) void keep(int, int, int, int, int, int, uint64_t *,
                                                        uint64_t *);

/* Both addresses are arguments on the stack. */
API uint64_t seventh(uint32_t a, uint32_t b) {
    uint64_t x = a, y = b;
    keep(a, b, 3, 4, 5, 6, &x, &y);
    x = a * 3;
    y = b * 5;
    *given = 9;
    return x * 3 + y;
}

/* The second address is the upper half of a copy of 16 bytes. */
API __attribute__((optimize("O2"))) uint64_t halved(uint64_t a, uint64_t b, uint64_t c) {
    uint64_t x = a, y = b, *volatile q[2];
    q[0] = &x;
    q[1] = &y;
    uint64_t *volatile r[2];
    _mm_storeu_si128((__m128i *)r, _mm_loadu_si128((__m128i *)q));
    y = b * 7;
    *r[1] = c;
    return y * 3;
}
