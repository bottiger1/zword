/* Values kept in stack slots, and slots that look like them but hold what
   something else wrote: an address handed on, an indexed store, a store of a
   part, another value on one path. */
/* t1-gcc */
#include "t1corpus.h"

T1_NOINLINE T1 int64_t pk_mix(int64_t a, int64_t b) {
    return (int64_t)((uint64_t)a * 3 + (uint64_t)(b ^ 5));
}
T1_NOINLINE T1 void pk_set(int64_t *p, int64_t v) { *p = v + 1; }
T1_NOINLINE T1 void pk_before(int64_t *p, int64_t v) { p[-1] += v; }

/* Nine products of eighteen numbers read before the first is written. */
T1_NOINLINE T1 void pk_matrix(int32_t *o, int32_t *a, int32_t *b) {
    uint32_t a0 = a[0], a1 = a[1], a2 = a[2], a3 = a[3], a4 = a[4], a5 = a[5], a6 = a[6],
             a7 = a[7], a8 = a[8];
    uint32_t b0 = b[0], b1 = b[1], b2 = b[2], b3 = b[3], b4 = b[4], b5 = b[5], b6 = b[6],
             b7 = b[7], b8 = b[8];
    o[0] = a0 * b0 + a1 * b3 + a2 * b6;
    o[1] = a0 * b1 + a1 * b4 + a2 * b7;
    o[2] = a0 * b2 + a1 * b5 + a2 * b8;
    o[3] = a3 * b0 + a4 * b3 + a5 * b6;
    o[4] = a3 * b1 + a4 * b4 + a5 * b7;
    o[5] = a3 * b2 + a4 * b5 + a5 * b8;
    o[6] = a6 * b0 + a7 * b3 + a8 * b6;
    o[7] = a6 * b1 + a7 * b4 + a8 * b7;
    o[8] = a6 * b2 + a7 * b5 + a8 * b8;
}
/* Values that live over calls, more than there are preserved registers. */
T1_NOINLINE T1 int64_t pk_calls(int32_t a, int32_t b, int32_t c, int32_t d) {
    uint64_t p = pk_mix(a, b), q = pk_mix(b, c), r = pk_mix(c, d), s = pk_mix(d, a);
    uint64_t t = pk_mix(p, q), u = pk_mix(q, r), v = pk_mix(r, s), w = pk_mix(s, p);
    uint64_t x = pk_mix(t, u), y = pk_mix(v, w);
    return (p ^ q ^ r ^ s) + (t ^ u) + (v ^ w) + (x ^ y) + (uint64_t)pk_mix(x, p) + a + b + c + d;
}
/* The callee writes the slot. */
T1_NOINLINE T1 int64_t pk_handed(int64_t a, int64_t b) {
    int64_t v = a & 0xffff;
    int64_t before = v * 2;
    pk_set(&v, b & 0xff);
    return before + v;
}
/* The callee writes the slot below the address it is handed. */
T1_NOINLINE T1 int64_t pk_below(int64_t a, int64_t b) {
    int64_t v[2];
    v[0] = a & 0xffff;
    v[1] = b & 0xff;
    pk_before(&v[1], 7);
    return v[0] * 3 + v[1];
}
T1_NOINLINE T1 int64_t pk_volatile(int32_t a, int32_t b) {
    volatile int64_t v = a;
    int64_t first = v;
    v = (int64_t)b * 3;
    return first * 5 + v;
}
/* The indexed store may write the element read again. */
T1_NOINLINE T1 int64_t pk_indexed(int32_t a, int32_t i, int32_t x) {
    int32_t v[4];
    v[0] = a;
    v[1] = a ^ 1;
    v[2] = a ^ 2;
    v[3] = a ^ 3;
    v[i & 3] = x;
    return (int64_t)v[0] * 3 + v[2];
}
T1_NOINLINE T1 int64_t pk_pointer(int32_t a, int32_t b, int32_t c) {
    int32_t v = a, w = b;
    int32_t *volatile p = (c & 1) ? &v : &w;
    *p = c;
    return (int64_t)v * 7 + w;
}
/* Written on one path only after the first store. */
T1_NOINLINE T1 int64_t pk_path(int32_t a, int32_t b, int32_t c) {
    volatile int32_t v = a;
    if (c > 3)
        v = b;
    pk_mix(a, b);
    return (int64_t)v + c;
}
T1_NOINLINE T1 int64_t pk_loop(int32_t a, int32_t n) {
    volatile int32_t v = a;
    int64_t sum = 0;
    for (int i = 0; i < (n & 7); i++) {
        sum += v;
        v = (int32_t)(pk_mix(i, a) & 0xff);
    }
    return sum + v;
}
/* One byte of the slot is written again. */
T1_NOINLINE T1 int64_t pk_part(int32_t a, int32_t b) {
    union { int32_t whole; uint8_t part[4]; } volatile u;
    u.whole = a;
    u.part[1] = (uint8_t)b;
    return u.whole;
}
/* A part of the slot is read. */
T1_NOINLINE T1 int64_t pk_low(int64_t a, int32_t b) {
    union { int64_t whole; int32_t low; } volatile u;
    u.whole = a;
    return (int64_t)u.low + b;
}
/* The frame's distance to another array, one pointer over both. */
T1_NOINLINE T1 int64_t pk_distance(int32_t *a, int32_t b) {
    volatile int32_t v[8];
    uint64_t sum = 0;
    for (int i = 0; i < 8; i++)
        v[i] = b ^ i;
    for (int i = 0; i < 8; i++)
        sum += (uint64_t)((int64_t)a[i] * v[i]);
    return sum;
}
/* A computed allocation below the locals (Windows: it needs a stack probe
   function the images do not link). */
#ifndef _WIN32
T1_NOINLINE T1 int64_t pk_alloca(int32_t a, int32_t n) {
    volatile int32_t keep = a;
    int32_t count = (n & 15) + 1;
    volatile int32_t *p = __builtin_alloca((uint32_t)count * 4);
    for (int i = 0; i < count; i++)
        p[i] = a ^ i;
    return (int64_t)p[count - 1] + keep;
}
#endif
