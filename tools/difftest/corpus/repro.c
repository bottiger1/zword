/* Reduced forms of differences the long runs found: each function is a
 * small program that shows one. */
#include "t1corpus.h"

/* 64-bit product of a zero-extended 32-bit value inside a larger
 * expression. */
T1 uint64_t rp_mul_u32_and(uint32_t a, const uint8_t *p) {
    return ((uint64_t)a * (uint64_t)a) & (0 - (uint64_t)p[a & 31]);
}

/* A movdqu memory operand at any alignment. */
T1 int32_t rp_sum4_unaligned(const int32_t *p) { return p[7] + p[8] + p[9] + p[10] + p[11]; }

/* -O0: a divide whose divisor is in memory. */
T1 int32_t rp_div_mem(uint16_t a, uint32_t b) {
    int32_t q = a;
    if (b != 0) q = (int32_t)a / (int32_t)b;
    return q;
}

/* -O0: a pointer parameter kept in its slot and read back through it. */
struct rp_bits {
    uint32_t lo : 3;
    uint32_t hi : 29;
};
T1 void rp_bits_set(struct rp_bits *b, int32_t v) {
    b->lo = (uint32_t)v & 7;
    b->hi = b->hi + 1;
}

/* -O0 Microsoft x64: an unused double that arrives on the stack. */
T1 int8_t rp_unused_stack_double(uint16_t a, int16_t b, uint8_t c, int64_t d, double e) {
    return (int8_t)(c + 1);
}

/* An index below a local array's element the pointer was taken from. */
T1 int64_t rp_neg_index(int64_t k, int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    int64_t *p = &a[3];
    p[k % 3] = v;
    return a[0] + a[1] * 3 + a[2] * 5 + a[5] * 7;
}

/* An identity on a double: the code is `ret`. */
T1 double rp_identity(double a) { return a - 0.0; }

/* A compare that is true for NaN operands, compiled without a parity
 * test. */
T1 _Bool rp_eq_or_unordered(float a, float b) { return !(a < b) && !(a > b); }
