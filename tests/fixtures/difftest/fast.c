/* Fixture for tests/differential.rs (tools/difftest/difftest.py fast): one
 * or two functions of each corpus family. The images beside this file are
 * built from it by `difftest.py fixtures`; known.txt lists what the harness
 * finds on them. */
/* t1-raw */
#include "t1corpus.h"

T1 int32_t fx_eq_f(float a, float b) { return a == b; }
T1 int32_t fx_nlt_d(double a, double b) { return !(a < b); }
T1 int32_t fx_ordered_f(float a, float b) { return a == a && b == b; }
T1 float fx_clamp01_f(float a) { return a > 0.0f ? (a < 1.0f ? a : 1.0f) : 0.0f; }

T1 float fx_from_u64_f(uint64_t a) { return (float)a; }
T1 int32_t fx_to_i32_f(float a) {
    if (!(a > -2147483649.0f && a < 2147483648.0f)) return -7;
    return (int32_t)a;
}
T1 double fx_negate(double a) { return -a; }
T1 double fx_recip(double x) { return 1.0 / x; }

T1 int32_t fx_add8(int8_t a, int8_t b) { return a + b; }
T1 int64_t fx_mulhi_s(int64_t a, int64_t b) { return (int64_t)(((__int128)a * b) >> 64); }
T1 int32_t fx_div_by_minus_3(int32_t a) { return a / -3; }
T1 uint32_t fx_div_u32(uint32_t a, uint32_t b) { return b ? a / b : 5; }
T1 int8_t fx_sar8(int8_t a, int32_t n) { return (int8_t)(a >> (n & 7)); }
T1 uint8_t fx_rotl8(uint8_t a, int32_t n) { return (uint8_t)((a << (n & 7)) | (a >> ((8 - n) & 7))); }
T1 int32_t fx_cmp3u(uint32_t a, uint32_t b) { return (a > b) - (a < b); }
T1 _Bool fx_bool_xor(_Bool a, _Bool b) { return a != b; }

T1 int64_t fx_load_index_sext(const int64_t *p, int8_t k) { return p[k]; }
T1 int32_t fx_swap(int32_t *p, int32_t *q) {
    int32_t t = *p;
    *p = *q;
    *q = t;
    return t;
}
T1 int64_t fx_neg_index_stack(int64_t k, int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    int64_t *p = &a[3];
    p[k % 3] = v;
    return a[0] + a[1] * 3 + a[2] * 5 + a[5] * 7;
}

struct fx_bits {
    uint32_t lo : 3;
    uint32_t mid : 5;
    uint32_t hi : 17;
};
T1 void fx_bits_write(struct fx_bits *b, int32_t v) {
    b->lo = (uint32_t)v & 7;
    b->mid = (uint32_t)(v >> 3) & 0xf;
    b->hi = b->hi + 3;
}

T1 uint32_t fx_sum_to(uint32_t n) {
    uint32_t s = 0;
    for (uint32_t i = 0; i < (n & 0xff); i++) s += i * i;
    return s;
}
T1 int32_t fx_switch(int32_t k) {
    switch (k & 7) {
    case 0: return 10;
    case 1: return -4;
    case 3: return k * 2;
    case 4: return k ^ 0x55;
    case 6: return 99;
    default: return 0;
    }
}

T1_NOINLINE T1 double fx_mix(int32_t a, double b, int64_t c, float d) { return a * b + (double)c - d; }
T1 double fx_call_mix(int32_t a, double b) { return fx_mix(a, b, (int64_t)a * 3, (float)b) + 1.0; }

int32_t fx_counter;
T1 int32_t fx_bump(int32_t by) {
    fx_counter = (int32_t)((uint32_t)fx_counter + (uint32_t)by);
    return fx_counter;
}
