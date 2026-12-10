/* Fixture for tests/differential.rs: switches whose selector is bounded by
 * an `and` mask, which compilers dispatch through a table with no range
 * check, beside guarded ones in the same functions. */
#include "t1corpus.h"

T1 uint32_t ms_pick8(uint32_t x, uint32_t y) {
    switch (x & 7) {
    case 0: return y * 13;
    case 1: return y ^ 0x54321;
    case 2: return y >> 2;
    case 3: return y | 41;
    case 4: return y + 23;
    case 5: return y * y;
    case 6: return y & 511;
    default: return y - 71;
    }
}

T1 uint32_t ms_pick4(uint32_t x, uint32_t y) {
    switch (x & 3) {
    case 0: return y * 7;
    case 1: return y ^ 0x1234;
    case 2: return y >> 3;
    default: return y + 99;
    }
}

T1 uint64_t ms_pick16_shifted(uint64_t x, uint64_t y) {
    switch ((x >> 4) & 15) {
    case 0: return y + 1;
    case 1: return y * 3;
    case 2: return y ^ 0x77;
    case 3: return y - 5;
    case 4: return y << 2;
    case 5: return y >> 1;
    case 6: return y | 0x100;
    case 7: return y & 0xff;
    case 8: return y * y;
    case 9: return ~y;
    case 10: return y + 1000;
    case 11: return y * 11;
    case 12: return y ^ x;
    case 13: return x - y;
    case 14: return x + y;
    default: return 0;
    }
}

/* The mask leaves values the table does not cover: a guard remains. */
T1 int32_t ms_sparse_mask(uint32_t x, int32_t y) {
    switch (x & 0x1f) {
    case 0: return y + 2;
    case 1: return y * 5;
    case 2: return y - 9;
    case 3: return y ^ 3;
    case 4: return y << 1;
    case 5: return y >> 2;
    case 6: return -y;
    default: return 7;
    }
}

/* A masked switch inside a loop, accumulating. */
T1 uint32_t ms_loop(const uint8_t *p, uint32_t n) {
    uint32_t s = 0;
    n &= 63;
    for (uint32_t i = 0; i < n; i++) {
        switch (p[i] & 7) {
        case 0: s += 1; break;
        case 1: s *= 3; break;
        case 2: s ^= 0x55; break;
        case 3: s -= 7; break;
        case 4: s = s << 1; break;
        case 5: s = s >> 1; break;
        case 6: s += p[i]; break;
        default: s = ~s; break;
        }
    }
    return s;
}
