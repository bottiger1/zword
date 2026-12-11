/* Definitions shared by the runner (runner.c) and the generated table
 * (tests.c). The buffer fill must stay identical to difftest.py's `fill`,
 * which gives the emulator the same initial memory. */
#ifndef T1_H
#define T1_H

#include <stddef.h>
#include <stdint.h>

#include "zr_runtime.h"

#define T1_BUF_COUNT 4
#define T1_BUF_SIZE 0x2000ULL
#define T1_BUF_BASE 0x3e00000000ULL
/* Buffers are 16 KiB apart: an unmapped guard range follows each. */
#define T1_BUF_ADDR(s) (T1_BUF_BASE + (uint64_t)(s) * 0x4000ULL)
/* The stack the text's `rsp` names: zeroed before every run. */
#define T1_STK_BASE 0x3e10000000ULL
#define T1_STK_SIZE 0x10000ULL
#define T1_STK_ENTRY (T1_STK_BASE + 0xbff8ULL) /* 8 below a 16-byte boundary */

typedef struct {
    const char *name;
    uint64_t native;
    void *text; /* the text's wrapper, or 0 when the text did not compile */
    void (*invoke)(void *fn, const uint64_t *args, uint64_t *ret); /* ret: two words */
    int nargs;
    char ret; /* v void, f float, d double, i integer or pointer (compared at its width), s a
                 System V structure in two registers (both eightbytes compared) */
    int ninputs;
    const uint64_t *inputs; /* per input: nargs argument words, fill kind, fill seed */
} t1_test;

extern const t1_test t1_tests[];
extern const int t1_ntests;

/* Native calls with whole XMM argument registers (runner.c), and the
 * registers the callee left. */
void t1_sysv_call_lanes(zr_u64 target, const zr_u64 *g, const unsigned __int128 *x, const zr_u64 *s);
void t1_ms_call_lanes(zr_u64 target, const zr_u64 *g, const unsigned __int128 *x, const zr_u64 *s);
extern uint64_t t1_last_rax;
extern unsigned __int128 t1_last_xmm0;

static inline uint64_t t1_mix(uint64_t *state) {
    uint64_t z = (*state += 0x9e3779b97f4a7c15ULL);
    z = (z ^ (z >> 30)) * 0xbf58476d1ce4e5b9ULL;
    z = (z ^ (z >> 27)) * 0x94d049bb133111ebULL;
    return z ^ (z >> 31);
}

static const uint64_t t1_edge_doubles[] = {
    0x0000000000000000ULL, 0x8000000000000000ULL, 0x3ff0000000000000ULL, 0xbff0000000000000ULL,
    0x3fe0000000000000ULL, 0xc004000000000000ULL, 0x41e0000000000000ULL, 0xc1e0000000200000ULL,
    0x41f0000000000000ULL, 0x43e0000000000000ULL, 0x43f0000000000000ULL, 0x7ff0000000000000ULL,
    0xfff0000000000000ULL, 0x7ff8000000000000ULL, 0xfff8000000000000ULL, 0x0000000000000001ULL,
    0x7fefffffffffffffULL, 0x3fdfffffffffffffULL, 0x4202a05f20000000ULL, 0xc202a05f20000000ULL,
};
static const uint32_t t1_edge_floats[] = {
    0x00000000u, 0x80000000u, 0x3f800000u, 0xbf800000u, 0x3f000000u, 0xc0200000u, 0x4f000000u, 0xcf000001u,
    0x4f800000u, 0x5f000000u, 0x5f800000u, 0x7f800000u, 0xff800000u, 0x7fc00000u, 0xffc00000u, 0x00000001u,
    0x7f7fffffu, 0x3effffffu, 0x501502f9u, 0xd01502f9u,
};
#define T1_NEDGE 20

/* Buffer contents for a fill kind: 0 zeros, 1 small 32-bit integers
 * (-16..16), 2 random bytes, 3 doubles (edge values and small ones),
 * 4 floats (edge values). */
static inline void t1_fill(unsigned char *p, size_t n, uint64_t kind, uint64_t seed, int slot) {
    int finite = (kind & 8) != 0;
    kind &= 7;
    uint64_t state = seed * 31 + (uint64_t)slot + 1;
    for (size_t i = 0; i + 8 <= n; i += 8) {
        uint64_t r = t1_mix(&state), w = 0;
        switch (kind) {
        case 1: {
            uint32_t lo = (uint32_t)((int32_t)((r & 0xffffffffULL) % 33) - 16);
            uint32_t hi = (uint32_t)((int32_t)((r >> 32) % 33) - 16);
            w = (uint64_t)lo | ((uint64_t)hi << 32);
            break;
        }
        case 2: w = r; break;
        case 3:
            if ((r >> 60) & 1) {
                double d = (double)((int64_t)((r >> 8) & 0xffff) - 32768) / 16.0;
                __builtin_memcpy(&w, &d, 8);
            } else {
                w = t1_edge_doubles[(r & 0xffff) % T1_NEDGE];
            }
            break;
        case 4:
            w = (uint64_t)t1_edge_floats[(r & 0xffff) % T1_NEDGE] |
                ((uint64_t)t1_edge_floats[((r >> 16) & 0xffff) % T1_NEDGE] << 32);
            break;
        default: w = 0;
        }
        /* Kind | 8: infinities and NaNs become 1.0. */
        if (finite && kind == 3 && ((w >> 52) & 0x7ff) == 0x7ff) w = 0x3ff0000000000000ULL;
        if (finite && kind == 4) {
            uint64_t lo = w & 0xffffffffULL, hi = w >> 32;
            if (((lo >> 23) & 0xff) == 0xff) lo = 0x3f800000;
            if (((hi >> 23) & 0xff) == 0xff) hi = 0x3f800000;
            w = lo | (hi << 32);
        }
        __builtin_memcpy(p + i, &w, 8);
    }
}

static inline double t1_d(uint64_t bits) {
    double d;
    __builtin_memcpy(&d, &bits, 8);
    return d;
}
static inline float t1_f(uint64_t bits) {
    float f;
    uint32_t b = (uint32_t)bits;
    __builtin_memcpy(&f, &b, 4);
    return f;
}
static inline uint64_t t1_bd(double d) {
    uint64_t b;
    __builtin_memcpy(&b, &d, 8);
    return b;
}
static inline uint64_t t1_bf(float f) {
    uint32_t b;
    __builtin_memcpy(&b, &f, 4);
    return b;
}

#endif
