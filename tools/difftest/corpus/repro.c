/* Reduced forms of differences the long runs found: each function is a
 * small program that shows one. */
#include "t1corpus.h"

typedef float t1_v2f __attribute__((vector_size(8), aligned(4)));
typedef double t1_v2d __attribute__((vector_size(16)));
typedef uint8_t t1_v16 __attribute__((vector_size(16), aligned(1)));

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

/* CVTPS2PD of 8 bytes of memory at any alignment. */
T1 double rp_widen_pair(const float *p) {
    t1_v2d v = __builtin_convertvector(*(const t1_v2f *)(p + 3), t1_v2d);
    return v[0] + v[1];
}

/* An unaligned 16-byte copy. */
T1 void rp_copy16(uint8_t *d, const uint8_t *s) { *(t1_v16 *)(d + 1) = *(const t1_v16 *)(s + 3); }

/* Divides and multiplies whose operand is memory or a high byte register,
 * and whose dividend's high half is not the extension of its low half:
 * the effect forms (inline assembly; the guards keep the quotient in
 * range). */
T1 uint32_t rp_div_hilo_mem(uint32_t hi, uint32_t lo, const uint32_t *d) {
    uint32_t q = lo, r = hi;
    if (d[1] == 0 || hi >= d[1]) return 0xffffffff;
    __asm__("divl %2" : "+a"(q), "+d"(r) : "m"(d[1]) : "cc");
    return q * 3 + r;
}
T1 uint32_t rp_div16_mem(uint16_t hi, uint16_t lo, const uint16_t *d) {
    uint16_t q = lo, r = hi;
    if (d[2] == 0 || hi >= d[2]) return 0x10000;
    __asm__("divw %2" : "+a"(q), "+d"(r) : "m"(d[2]) : "cc");
    return ((uint32_t)r << 16) | q;
}
T1 uint32_t rp_div8_high(uint16_t n, uint32_t d) {
    uint32_t dh = (d >> 8) & 0xff;
    uint16_t ax = n;
    if (dh == 0 || (uint32_t)(n >> 8) >= dh) return 0x10000;
    __asm__("divb %h1" : "+a"(ax) : "Q"(d) : "cc");
    return ax;
}
T1 uint32_t rp_mul8_mem(uint8_t a, const uint8_t *p) {
    uint16_t r = a;
    __asm__("mulb %1" : "+a"(r) : "m"(p[5]) : "cc");
    return r;
}

/* A generated program (seed 15, f0) whose -O1/-O2 text gives an effect's
 * register result to a variable of a vector type. */
T1 int16_t rp_vector_result(float p0, double p1, double p2, double *p3, _Bool p4) {
    double v0 = (double)p0;
    int8_t v1 = (int8_t)((uint32_t)((int8_t)0xdeadbeef) << (((int8_t)p4) & 31));
    uint8_t arr[32];
    for (int32_t k = 0; k < 32; k++) arr[k] = (uint8_t)(k * 3 + 1);
    uint8_t *mid = arr + 16;
    v1 = (int8_t)((uint32_t)v1 + (uint32_t)((int8_t)((uint32_t)((int8_t)(((float)v0) > -129.0 && ((float)v0) < 128.0 ? (int8_t)((float)v0) : (int8_t)0xdeadbeef)) + (uint32_t)((int8_t)v1))));
    v1 = (int8_t)(((int64_t)3) != ((int64_t)mid[((int32_t)(v1 & 31) - 16)]));
    switch ((uint32_t)((uint32_t)((uint32_t)(((((uint16_t)0x8000) >= ((uint16_t)p4)) ? ((uint32_t)mid[((int32_t)(v1 & 31) - 16)]) : ((uint32_t)0))) + (uint32_t)0xffff)) & 7) {
    case 2:
        if (((int8_t)p4) >= ((int8_t)((uint32_t)((int8_t)0) << (((int8_t)p4) & 31)))) return (int16_t)(0u - (uint32_t)((int16_t)(((int16_t)v1) / 3)));
    case 3:
        if (((((uint64_t)v1) < ((uint64_t)v1)) && (((int8_t)0x8000) > ((int8_t)p4))) || ((((uint16_t)mid[((int32_t)(v1 & 31) - 16)]) < ((uint16_t)127)) || (((int16_t)v1) >= ((int16_t)mid[((int32_t)(v1 & 31) - 16)])))) {
            v0 = (double)p2;
        }
        break;
    case 4:
        mid[((int32_t)(v1 & 31) - 16)] = (uint8_t)~((uint8_t)((int8_t)p4));
        break;
    case 6:
        v0 = (double)((int64_t)(0u - (uint64_t)((int64_t)v1)));
        break;
    case 7:
        v0 = __builtin_fabs((double)p2);
        break;
    default:
        v1 = (int8_t)v1;
        break;
    }
    p3[((int32_t)(v1 & 31) - 16)] = ((((double)p2) != ((double)p2)) ? ((((double)v0) - ((double)p2))) : (((((uint32_t)p4) < ((uint32_t)p4)) ? ((double)p2) : ((double)p0))));
    v1 = (int8_t)(((int64_t)(((int32_t)v1) <= ((int32_t)0x7fffffff))) >= ((int64_t)255));
    for (int32_t i1 = 0; i1 < (int32_t)(((uint32_t)((uint32_t)((uint32_t)p4) - (uint32_t)((uint32_t)mid[((int32_t)(v1 & 31) - 16)]))) & 7); i1++) {
        v1 = (int8_t)((uint32_t)v1 + (uint32_t)((int8_t)16));
        v1 = (int8_t)((((int8_t)mid[((int32_t)(v1 & 31) - 16)]) >= ((int8_t)mid[((int32_t)(i1 & 31) - 16)])) || (((int16_t)i1) == ((int16_t)100)));
    }
    return (int16_t)(((v0) > -32769.0 && (v0) < 32768.0 ? (uint32_t)(int16_t)(v0) : (uint32_t)7) + (uint32_t)v1);
}

/* Overflow checks of one-operand multiplies: CF and OF after MUL/IMUL. */
T1 int32_t rp_mulov_u8(uint8_t a, uint8_t b) { uint8_t r; return __builtin_mul_overflow(a, b, &r) ? -1 : r; }
T1 int32_t rp_mulov_u16(uint16_t a, uint16_t b) { uint16_t r; return __builtin_mul_overflow(a, b, &r) ? -1 : r; }
T1 int32_t rp_imul8_flags(int8_t a, const int8_t *p) {
    uint16_t ax = (uint8_t)a;
    uint8_t cf;
    __asm__("imulb 1(%%rsi)\n\tsetc %1" : "+a"(ax), "=q"(cf) : "S"(p) : "cc", "memory");
    return cf ? 100000 + ax : ax;
}
T1 int64_t rp_mul32_flags(uint32_t a, uint32_t b) {
    uint32_t lo = a, hi;
    uint8_t of;
    __asm__("mull %3\n\tseto %2" : "+a"(lo), "=d"(hi), "=q"(of) : "r"(b) : "cc");
    return of ? -(int64_t)hi : (int64_t)lo;
}
T1 int64_t rp_imul64_flags(int64_t a, const int64_t *p) {
    int64_t lo = a, hi;
    uint8_t cf;
    __asm__("imulq 8(%%rsi)\n\tsetc %2" : "+a"(lo), "=d"(hi), "=q"(cf) : "S"(p) : "cc", "memory");
    return cf ? hi ^ 0x5555 : lo;
}

/* Frame addresses that come back into the function by other routes than
 * a load of the slot they were stored in; each writes below the element it
 * let go of, inside the array. */
#define RP_SUM(a) (a[0] + a[1] * 3 + a[2] * 5 + a[3] * 7 + a[4] * 11 + a[5] * 13)
T1 int64_t rp_frame_ptrptr(int64_t k, int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    int64_t *p = &a[4];
    int64_t **pp = &p;
    (*pp)[(k & 1) - 3] = v;
    return RP_SUM(a);
}
struct rp_holder {
    int64_t *p;
    int64_t n;
};
T1 int64_t rp_frame_holder(int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    struct rp_holder h;
    struct rp_holder *hp = &h;
    hp->p = &a[3];
    hp->n = 2;
    hp->p[-hp->n] = v;
    return RP_SUM(a);
}
T1 int64_t rp_frame_ptr_array(int64_t k, int64_t v) {
    int64_t *ptrs[2];
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    ptrs[0] = &a[3];
    ptrs[1] = &a[4];
    ptrs[k & 1][-3] = v;
    return RP_SUM(a);
}
T1 int64_t rp_frame_var_store(int64_t k, int64_t v) {
    int64_t *ptrs[2];
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    ptrs[0] = &a[5];
    ptrs[k & 1] = &a[3];
    ptrs[0][-2] = v;
    return RP_SUM(a);
}
int64_t *rp_g_frame_ptr;
T1 int64_t rp_frame_global(int64_t k, int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    rp_g_frame_ptr = &a[3];
    rp_g_frame_ptr[-1 - (k & 1)] = v;
    rp_g_frame_ptr = 0;
    return RP_SUM(a);
}

/* A callee given the middle of an array writes below it. */
T1_NOINLINE T1 void rp_neg_store(int64_t *p, int64_t v) { p[-2] = v; }
T1 int64_t rp_callee_neg(int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    rp_neg_store(&a[3], v);
    return RP_SUM(a);
}
