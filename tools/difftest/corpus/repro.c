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

/* Pointers to frame array elements kept in frame slots (-O0) and walked
   below where they start, and element addresses handed to callees that
   step below them. */
T1 int32_t rp_walk_down(uint32_t n) {
    int a[8];
    a[0] = 7;
    a[4] = 1;
    int *p = &a[4];
    n %= 6;
    while (n--) {
        *p = (int)n + 2;
        p--;
    }
    return a[0];
}
T1 int32_t rp_walk_two(uint32_t n) {
    int a[8];
    a[0] = 7;
    a[7] = 1;
    int *p = &a[5], *q = &a[4];
    n %= 5;
    while (n--) {
        *q = (int)n + 2;
        q = p - 2;
        p = p - 1;
    }
    return a[0];
}
T1 int32_t rp_walk_nested(uint32_t o, uint32_t i) {
    int a[8];
    a[0] = 7;
    a[7] = 1;
    int *row = &a[4];
    o %= 6;
    i %= 4;
    while (o--) {
        int *p = row;
        for (uint32_t k = 0; k < i; k++) *p++ = (int)(k + o) + 2;
        row--;
    }
    return a[0];
}
T1 int32_t rp_walk_cmp(uint32_t lim) {
    int a[8];
    a[0] = 7;
    a[7] = 1;
    int *p = &a[6];
    while (p >= &a[lim & 7]) {
        *p = (int)(p - a) + 2;
        p--;
    }
    return a[0];
}
T1 int32_t rp_walk_zigzag(uint32_t n) {
    int a[8];
    a[0] = 7;
    a[7] = 1;
    int *p = &a[4];
    n %= 5;
    while (n--) {
        p[1] = (int)n + 2;
        p = p + 1;
        p = p - 2;
        *p = (int)n + 3;
    }
    return a[0];
}
T1 int32_t rp_walk_stride(uint32_t n, uint32_t k) {
    int a[8];
    a[0] = 7;
    a[7] = 1;
    int *p = &a[4 + (k & 2)];
    n %= 4;
    while (n--) {
        *p = (int)n + 2;
        p -= 2;
    }
    return a[0];
}
T1 int32_t rp_walk_up(uint32_t n) {
    int a[8];
    a[0] = 7;
    a[7] = 1;
    int *p = &a[1];
    while (n-- && p < &a[8]) {
        *p = (int)n + 2;
        p++;
    }
    return a[0];
}
struct rp_walk_s {
    int x;
    int y[6];
    int z;
};
T1 int32_t rp_walk_member(uint32_t n) {
    struct rp_walk_s s;
    s.x = 7;
    s.z = 1;
    s.y[0] = 3;
    int *p = &s.y[3];
    n %= 5;
    while (n--) {
        *p = (int)n + 2;
        p--;
    }
    return s.x + s.y[0];
}
T1 int32_t rp_walk_slot(uint32_t n) {
    int a[8];
    int *pp[2];
    a[0] = 7;
    a[7] = 1;
    pp[0] = &a[4];
    pp[1] = 0;
    n %= 6;
    while (n--) {
        *pp[0] = (int)n + 2;
        pp[0]--;
    }
    return a[0];
}
T1_NOINLINE T1 void rp_clear_prev(int *p) { p[-1] = 0; }
/* Steps the pointer kept at `slot` back one int. */
T1_NOINLINE T1 void rp_step_back(int64_t *slot) { *slot -= 4; }
T1 int32_t rp_pass_mid(uint32_t v) {
    int a[8];
    a[3] = (int)v;
    a[4] = 1;
    rp_clear_prev(&a[4]);
    return a[3] + a[4];
}
T1 int32_t rp_pass_slot(uint32_t v) {
    int a[8];
    int *p;
    a[3] = (int)v;
    a[4] = 1;
    p = &a[4];
    rp_step_back((int64_t *)&p);
    *p = 0;
    return a[3] + a[4];
}

/* Routes by which a callee hands a frame address back, and calls that
   reach no more of the frame than C says. */
T1_NOINLINE T1 int64_t *rp_same(int64_t *p) {
    __asm__("" : "+r"(p));
    return p;
}
T1_NOINLINE T1 int64_t rp_ident(int64_t x) {
    __asm__("" : "+r"(x));
    return x;
}
T1 int64_t rp_ret_ptr(int64_t v) {
    int64_t a[6];
    int64_t *q = rp_same(&a[3]);
    a[0] = 11;
    a[1] = 12;
    a[2] = 13;
    a[3] = 14;
    a[4] = 15;
    a[5] = 16;
    q[-2] = v;
    return RP_SUM(a);
}
int64_t *rp_kept;
T1_NOINLINE T1 void rp_stash(int64_t *p) { rp_kept = p; }
T1_NOINLINE T1 void rp_poke(int64_t v) {
    if (rp_kept) rp_kept[-2] = v;
    rp_kept = 0;
}
T1 int64_t rp_two_calls(int64_t v) {
    int64_t a[6];
    rp_stash(&a[3]);
    a[0] = 11;
    a[1] = 12;
    a[2] = 13;
    a[3] = 14;
    a[4] = 15;
    a[5] = 16;
    rp_poke(v);
    return RP_SUM(a);
}
T1 int64_t rp_load_kept(int64_t v) {
    int64_t a[6];
    rp_stash(&a[3]);
    a[0] = 11;
    a[1] = 12;
    a[2] = 13;
    a[3] = 14;
    a[4] = 15;
    a[5] = 16;
    int64_t *p = rp_kept;
    rp_kept = 0;
    p[-2] = v;
    return RP_SUM(a);
}
T1_NOINLINE T1 void rp_out(int64_t **out, int64_t *p) {
    __asm__("" : "+r"(p));
    *out = p;
}
T1 int64_t rp_out_param(int64_t v) {
    int64_t a[6];
    int64_t *q = 0;
    rp_out(&q, &a[3]);
    a[0] = 11;
    a[1] = 12;
    a[2] = 13;
    a[3] = 14;
    a[4] = 15;
    a[5] = 16;
    q[-2] = v;
    return RP_SUM(a);
}
T1 int64_t rp_dead_ptr(int64_t x, int64_t y) {
    int64_t z = x * 3;
    int64_t *unused = &z;
    (void)unused;
    int64_t w = rp_ident(y);
    return z + w + x;
}
T1 int64_t rp_memset_init(int64_t x, int64_t y) {
    int64_t a[16] = {0};
    a[3] = x;
    int64_t w = rp_ident(y);
    return a[3] + a[5] + w + x + y;
}
struct rp_big {
    int64_t v[12];
};
T1 int64_t rp_memcpy_copy(const struct rp_big *s, int64_t x) {
    struct rp_big t = *s;
    int64_t w = rp_ident(x);
    return t.v[1] + t.v[11] + w + x;
}
T1_NOINLINE T1 void rp_seven(int64_t a, int64_t b, int64_t c, int64_t d, int64_t *p, int64_t e, int64_t *q) {
    p[-2] = a + b + c + d + e;
    if (q) q[-1] = 1;
}
T1 int64_t rp_stack_arg(int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    rp_seven(v, 1, 2, 3, &a[3], 4, &a[5]);
    return RP_SUM(a);
}

/* The alignment each vector instruction requires of its memory operand:
 * p + 4 (int32) is 16-aligned in the harness buffers, p + 1 and p + 3 are
 * not. */
typedef int32_t rp_v4i __attribute__((vector_size(16)));
typedef float rp_v4f __attribute__((vector_size(16)));
typedef float rp_v4f_u __attribute__((vector_size(16), aligned(1)));
T1 int32_t rp_cmpistri(const int8_t *p, int32_t a) {
    rp_v4i n = {a & 0x7f, a & 0x7f, a & 0x7f, a & 0x7f};
    int32_t r;
    __asm__("pcmpistri $0, %2, %1" : "=c"(r) : "x"(n), "m"(*(const rp_v4i *)(p + 3)) : "cc");
    return r;
}
T1 int32_t rp_lddqu(const int32_t *p) {
    rp_v4i v;
    __asm__("lddqu %1, %0" : "=x"(v) : "m"(*(const rp_v4i *)(p + 1)));
    return v[0] + v[1] + v[2] + v[3];
}
T1 int32_t rp_stream_load(int32_t *p) {
    rp_v4i v;
    __asm__("movntdqa %1, %0" : "=x"(v) : "m"(*(const rp_v4i *)(p + 4)));
    return v[0] + v[1] + v[2] + v[3];
}
T1 void rp_maskmov(int8_t *p, int32_t a) {
    rp_v4i v = {a, a, a, a};
    rp_v4i m = {0xff00ff, 0xff00ff, 0xff00ff, 0xff00ff};
    __asm__("maskmovdqu %1, %0" : : "x"(v), "x"(m), "D"(p + 3) : "memory");
}
T1 int32_t rp_pshufd_mem(const int32_t *p) {
    rp_v4i v;
    __asm__("pshufd $0x1b, %1, %0" : "=x"(v) : "m"(*(const rp_v4i *)(p + 4)));
    return v[0] + 2 * v[1] + 3 * v[2] + 4 * v[3];
}
T1 float rp_vaddps_mem(const float *p, float a) {
    rp_v4f s = {a, a, a, a};
    rp_v4f v;
    __asm__("vaddps %2, %1, %0" : "=x"(v) : "x"(s), "m"(*(const rp_v4f_u *)(p + 1)));
    return v[0] + v[2];
}
T1 float rp_vmovaps(const float *p, float a) {
    rp_v4f v;
    __asm__("vmovaps %1, %0" : "=x"(v) : "m"(*(const rp_v4f *)(p + 4)));
    return v[0] + v[3] + a;
}
T1 float rp_movaps_frame(float a, float b) {
    float buf[8] __attribute__((aligned(16))) = {a, b, a, b, 1, 2, 3, 4};
    rp_v4f v, w;
    __asm__("movaps %1, %0" : "=x"(v) : "m"(*(const rp_v4f *)buf));
    __asm__("movups %1, %0" : "=x"(w) : "m"(*(const rp_v4f_u *)(buf + 1)));
    v += w;
    return v[0] + v[2];
}
