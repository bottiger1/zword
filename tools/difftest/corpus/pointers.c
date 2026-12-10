/* Memory: negative indices into stack arrays and into argument buffers,
 * pointers that may alias, stores through narrower and wider types, byte
 * loads with sign extension, unaligned accesses, small copies and fills,
 * and pointer differences. Indices are masked into range, so every access
 * is in bounds whatever the arguments (argument pointers have 4 KiB on
 * either side, see t1corpus.h). */
#include "t1corpus.h"

/* A store through a pointer into the middle of a local array, with an
 * index that may be negative, then a read of an element before it. */
T1 int32_t pm_neg_index_stack(int32_t k) {
    int32_t a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    int32_t *p = &a[4];
    p[(k & 7) - 4] = 0;
    return a[0] * 1000 + a[1] * 100 + a[3] * 10 + a[7];
}
T1 int64_t pm_neg_index_stack64(int64_t k, int64_t v) {
    int64_t a[6] = {11, 12, 13, 14, 15, 16};
    int64_t *p = a + 3;
    p[(int32_t)(k % 3)] = v;
    return (int64_t)((uint64_t)a[0] + (uint64_t)a[1] * 3 + (uint64_t)a[2] * 5 + (uint64_t)a[5] * 7);
}
T1 int32_t pm_stack_loop(int32_t n, int32_t start) {
    int32_t a[16];
    for (int32_t i = 0; i < 16; i++) a[i] = i * 3;
    int32_t *p = &a[8];
    int32_t m = n & 7;
    for (int32_t i = -m; i < m; i++) p[i] += start & 0xff;
    return a[0] + a[4] + a[8] + a[15];
}
T1 uint8_t pm_byte_stack(uint32_t k, uint8_t v) {
    uint8_t b[32];
    for (int32_t i = 0; i < 32; i++) b[i] = (uint8_t)(i * 7);
    uint8_t *mid = b + 16;
    mid[(int32_t)(k & 31) - 16] = v;
    return (uint8_t)(b[0] + b[5] + b[16] + b[31]);
}

/* Argument buffers: negative offsets from the pointer. */
T1 void pm_store_neg(int32_t *p, int32_t k, int32_t v) { p[(k & 15) - 8] = v; }
T1 int32_t pm_load_neg(const int32_t *p, int32_t k) { return p[(k & 15) - 8]; }
T1 int64_t pm_load_index_sext(const int64_t *p, int8_t k) { return p[k]; }
T1 uint8_t pm_load_byte_index(const uint8_t *p, int16_t k) { return p[k / 16]; }

/* Aliasing: p and q may be the same or overlapping. */
T1 int32_t pm_alias_store_load(int32_t *p, int32_t *q) {
    *p = 1;
    *q = 2;
    return *p;
}
T1 int64_t pm_alias_sum(int64_t *p, int64_t *q, int64_t v) {
    *q = v;
    *p = (int64_t)((uint64_t)*p + 5);
    return (int64_t)((uint64_t)*q + (uint64_t)*p);
}
T1 void pm_alias_copy(int32_t *dst, const int32_t *src) {
    for (int32_t i = 0; i < 4; i++) dst[i] = (int32_t)((uint32_t)src[i] + 1);
}
T1 int32_t pm_alias_byte_int(int32_t *p, uint8_t *b) {
    *p = 0x01020304;
    *b = 0xff;
    return *p;
}

/* Narrow and wide accesses through casts. */
T1 int32_t pm_load_s8(const int8_t *p) { return p[0] + p[1] * 2; }
T1 uint32_t pm_load_u16(const uint16_t *p) { return p[0] + ((uint32_t)p[3] << 16); }
T1 int64_t pm_load_s16_ext(const int16_t *p, int32_t i) { return p[i & 63]; }
T1 uint32_t pm_unaligned_load(const uint8_t *p, int32_t off) {
    uint32_t v;
    __builtin_memcpy(&v, p + (off & 7), 4);
    return v;
}
T1 void pm_unaligned_store(uint8_t *p, int32_t off, uint64_t v) { __builtin_memcpy(p + (off & 15), &v, 8); }
T1 void pm_store_bytes(uint8_t *p, uint32_t v) {
    p[0] = (uint8_t)v;
    p[1] = (uint8_t)(v >> 8);
    p[2] = (uint8_t)(v >> 16);
    p[3] = (uint8_t)(v >> 24);
}
T1 uint32_t pm_load_bytes(const uint8_t *p) { return p[0] | p[1] << 8 | p[2] << 16 | (uint32_t)p[3] << 24; }
T1 void pm_fill(uint8_t *p, uint8_t c, uint32_t n) {
    for (uint32_t i = 0; i < (n & 63); i++) p[i] = c;
}
T1 void pm_copy(uint8_t *d, const uint8_t *s, uint32_t n) {
    for (uint32_t i = 0; i < (n & 63); i++) d[i] = s[i];
}
T1 void pm_zero_block(uint64_t *p) {
    for (int32_t i = 0; i < 8; i++) p[i] = 0;
}
T1 void pm_struct_copy(int32_t *d, const int32_t *s) {
    struct blk {
        int32_t v[9];
    };
    struct blk t;
    __builtin_memcpy(&t, s, sizeof t);
    t.v[0] ^= 1;
    __builtin_memcpy(d, &t, sizeof t);
}
T1 int64_t pm_ptr_diff(const int32_t *p, int32_t k) {
    const int32_t *q = p + (k & 31) - 16;
    return q - p;
}
T1 int32_t pm_ptr_cmp(const int32_t *p, const int32_t *q) {
    return (uintptr_t)p < (uintptr_t)q ? -1 : p == q ? 0 : 1;
}
T1 const int32_t *pm_ptr_ret(const int32_t *p, int32_t k) { return p + ((k & 15) - 8); }
T1 int32_t pm_swap(int32_t *p, int32_t *q) {
    int32_t t = *p;
    *p = *q;
    *q = t;
    return t;
}
T1 double pm_dot(const double *a, const double *b, int32_t n) {
    double s = 0;
    for (int32_t i = 0; i < (n & 15); i++) s += a[i] * b[i];
    return s;
}
T1 float pm_sum_f(const float *a, int32_t n) {
    float s = 0;
    for (int32_t i = 0; i < (n & 31); i++) s += a[i];
    return s;
}
T1 int32_t pm_find(const int32_t *a, int32_t v) {
    for (int32_t i = 0; i < 64; i++)
        if (a[i] == v) return i;
    return -1;
}
T1 int64_t pm_two_dim(int32_t i, int32_t j) {
    int64_t m[4][5];
    for (int32_t r = 0; r < 4; r++)
        for (int32_t c = 0; c < 5; c++) m[r][c] = r * 10 + c;
    m[i & 3][(j & 7) % 5] = -1;
    return m[0][0] + m[1][2] + m[3][4] + m[i & 3][0];
}

/* Frame arrays reached through a pointer that may go below where it
 * starts: a signed byte index, a struct row, and pointers walked or
 * lowered by a variable amount. Each may write a[0], which the function
 * then returns. */
T1 int32_t pm_frame_char_index(int8_t k) {
    char a[16];
    for (int32_t i = 0; i < 16; i++) a[i] = (char)i;
    char *p = &a[8];
    p[k >> 4] = 0;
    return a[0] + a[15];
}
struct pm_row { int32_t x, y, z; };
T1 int32_t pm_frame_struct_row(int32_t k) {
    struct pm_row s[4] = {{1, 2, 3}, {4, 5, 6}, {7, 8, 9}, {10, 11, 12}};
    struct pm_row *p = &s[2];
    p[(k & 3) - 2].y = 0;
    return s[0].y * 10 + s[3].y;
}
T1 int32_t pm_frame_walk_down(uint32_t n) {
    int32_t a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    int32_t *p = &a[7];
    uint32_t m = n % 9;
    while (m--) *p-- = 0;
    return a[0];
}
T1 int32_t pm_frame_walk_from(uint32_t n, uint32_t k) {
    int32_t a[8];
    a[0] = 7;
    a[7] = 1;
    int32_t *p = &a[4 + (k & 3)];
    uint32_t m = n % (6 + (k & 3));
    while (m--) {
        *p = 0;
        p--;
    }
    return a[0];
}
T1 int32_t pm_frame_lowered(uint32_t k) {
    int32_t a[8] = {1, 2, 3, 4, 5, 6, 7, 8};
    int32_t *p = &a[7];
    p -= (k & 7);
    *p = 0;
    return a[0];
}
