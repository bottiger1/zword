/* Fixture for tests/differential.rs: switches whose lowest case is not 0,
   so that the code tests the value less a bias: around zero, around the
   ends of the signed range, in 8, 16 and 64 bits, and with the difference
   read by the function itself too; and bool values a byte is written for
   over what the register held. Also built by GCC. */
/* t1-gcc */
#include "t1corpus.h"

T1 int32_t bi_around_zero(int32_t x, int32_t y) {
    switch (x) {
    case -3: return y * 13;
    case -2: return y ^ 0x54321;
    case -1: return y >> 2;
    case 0: return y | 41;
    case 1: return y + 23;
    case 2: return y * y;
    case 4: return y & 511;
    default: return y - 71;
    }
}

T1 uint32_t bi_wraps(uint32_t x, uint32_t y) {
    switch (x) {
    case 0xfffffffeu: return y * 13;
    case 0xffffffffu: return y ^ 0x54321;
    case 0: return y >> 2;
    case 1: return y | 41;
    case 2: return y + 23;
    case 3: return y * y;
    default: return y - 71;
    }
}

T1 int32_t bi_signed_ends(int32_t x, int32_t y) {
    switch ((int32_t)((uint32_t)x + 0x80000000u)) {
    case -2: return y * 13;
    case -1: return y ^ 0x54321;
    case 0: return y >> 2;
    case 1: return y | 41;
    case 2: return y + 23;
    case 3: return y * y;
    default: return y - 71;
    }
}

T1 int64_t bi_wide(int64_t x, int64_t y) {
    switch (x) {
    case -2: return y + 1;
    case -1: return y * 3;
    case 0: return y ^ 0x77;
    case 1: return y - 5;
    case 2: return y << 2;
    case 3: return ~y;
    default: return y >> 1;
    }
}

T1 int32_t bi_byte(uint8_t x, int32_t y) {
    switch (x) {
    case 253: return y * 13;
    case 254: return y ^ 0x54321;
    case 255: return y >> 2;
    case 251: return y | 41;
    case 252: return y + 23;
    case 249: return y * y;
    default: return y - 71;
    }
}

T1 int32_t bi_short(int16_t x, int32_t y) {
    switch (x) {
    case -2: return y * 13;
    case -1: return y ^ 0x54321;
    case 0: return y >> 2;
    case 1: return y | 41;
    case 2: return y + 23;
    case 3: return y * y;
    default: return y - 71;
    }
}

/* The difference is a value of the function's own. */
T1 int32_t bi_row_used(int32_t x, int32_t *out) {
    uint32_t row = (uint32_t)x + 2;
    *out = (int32_t)row;
    switch (row) {
    case 0: return 13;
    case 1: return 0x54321;
    case 2: return 9;
    case 3: return 41;
    case 5: return 23;
    case 7: return (int32_t)row * 3;
    default: return -71;
    }
}

T1_NOINLINE T1 int32_t bi_take(int32_t *p, int32_t v) { *p += v; return *p; }

/* The arms leave other work in the argument registers. */
T1 int32_t bi_calls(int32_t x, int32_t *p) {
    int32_t r = 0;
    switch (x) {
    case -1: r = bi_take(p, 3); break;
    case 0: *p = 7; break;
    case 1: r = bi_take(p, x + 5); break;
    case 2: *p ^= 0x55; r = 1; break;
    case 3: r = bi_take(p, *p); break;
    case 4: break;
    default: r = bi_take(p, -1);
    }
    return r + *p;
}

T1 uint64_t bi_kept_bits(uint64_t x, uint8_t y) {
    return (x & 0xffffffffffffff00ull) | (uint8_t)(y + 1);
}

T1 int32_t bi_truth(uint8_t kind, uint32_t flags, int32_t *p) {
    _Bool holds;
    switch (kind) {
    case 0: case 1: case 6: holds = !(flags & 0x40) && *p != 0; break;
    case 2: holds = *p == 9; break;
    case 3: case 5: holds = 0; break;
    case 4: holds = (flags & 3) != 0; break;
    default: holds = 1;
    }
    if (holds) bi_take(p, 1);
    return *p + holds;
}
