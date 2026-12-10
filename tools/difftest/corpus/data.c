/* Structures, bit-fields, unions, globals and read-only tables: field
 * access through pointers at mixed widths and signedness, read-modify-write
 * of bit-fields, nested arrays, global counters and lookup tables. Pointer
 * arguments are viewed as structures laid over the argument buffer. */
#include "t1corpus.h"

struct rec {
    int8_t tag;
    uint8_t flags;
    int16_t small;
    int32_t value;
    int64_t big;
    double ratio;
    float scale;
    uint32_t items[5];
};

struct bits {
    uint32_t lo : 3;
    uint32_t mid : 7;
    int32_t sfield : 5;
    uint32_t hi : 17;
};

union pun {
    uint64_t u;
    int32_t half[2];
    uint8_t bytes[8];
};

int32_t dt_counter = 5;
int64_t dt_total;
uint8_t dt_bytes[16] = {1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16};
double dt_scale = 2.5;
static const int32_t dt_table[8] = {3, 1, 4, 1, 5, 9, 2, 6};
static const double dt_dtable[4] = {0.5, -1.25, 3.0, -0.0};
static const uint8_t dt_crc_table[16] = {0x00, 0x1d, 0x3a, 0x27, 0x74, 0x69, 0x4e, 0x53,
                                         0xe8, 0xf5, 0xd2, 0xcf, 0x9c, 0x81, 0xa6, 0xbb};

T1 int64_t ds_read_fields(const struct rec *r) {
    return r->tag + r->flags * 3 + r->small * 5 + (int64_t)r->value * 7 + (r->big >> 20) + r->items[4];
}
T1 void ds_write_fields(struct rec *r, int32_t v) {
    r->tag = (int8_t)v;
    r->flags |= 0x80;
    r->small = (int16_t)(v >> 4);
    r->value = v;
    r->big = (int64_t)v * 4096;
    r->items[v & 3] = (uint32_t)v ^ 0xabcd;
}
T1 double ds_float_fields(const struct rec *r) {
    double d = r->ratio;
    if (!(d == d)) d = 0.0;
    return d * r->scale;
}
T1 int32_t ds_flag_test(const struct rec *r) { return (r->flags & 0x10) ? r->tag : -r->tag; }
T1 uint32_t ds_items_sum(const struct rec *r) {
    uint32_t s = 0;
    for (int32_t i = 0; i < 5; i++) s += r->items[i];
    return s;
}
T1 int32_t ds_bits_read(const struct bits *b) { return (int32_t)b->lo + (int32_t)b->mid * 8 + b->sfield * 1024 + (int32_t)(b->hi & 0xff); }
T1 void ds_bits_write(struct bits *b, int32_t v) {
    b->lo = (uint32_t)v;
    b->sfield = (int32_t)(v >> 3) & 15;
    b->hi += 3;
}
T1 int32_t ds_bits_local(uint32_t x) {
    struct bits b;
    __builtin_memcpy(&b, &x, 4);
    b.mid ^= 0x55;
    b.sfield = -3;
    uint32_t y;
    __builtin_memcpy(&y, &b, 4);
    return (int32_t)(y ^ x);
}
T1 int32_t ds_union(uint64_t v) {
    union pun p;
    p.u = v;
    return p.half[1] ^ p.bytes[2];
}
T1 int32_t ds_struct_local(int32_t a, int32_t b) {
    struct rec r = {0};
    r.value = a;
    r.items[2] = (uint32_t)b;
    r.small = (int16_t)a;
    return (int32_t)ds_read_fields(&r) & 0x7fffffff;
}

T1 int32_t dg_bump(int32_t k) {
    dt_counter = (int32_t)((uint32_t)dt_counter + (uint32_t)k);
    return dt_table[k & 7] + (dt_counter & 0xffff);
}
T1 int64_t dg_accumulate(int64_t v) {
    dt_total = (int64_t)((uint64_t)dt_total + (uint64_t)v);
    return dt_total;
}
T1 uint8_t dg_bytes(uint32_t i, uint8_t v) {
    dt_bytes[i & 15] ^= v;
    return (uint8_t)(dt_bytes[(i + 1) & 15] + dt_bytes[i & 15]);
}
T1 double dg_scale(double x) {
    double r = x * dt_scale;
    dt_scale = dt_scale + 1.0;
    return r;
}
T1 double dg_dtable(int32_t i, double x) { return dt_dtable[i & 3] * x; }
T1 uint8_t dg_crc4(const uint8_t *p, int32_t n) {
    uint8_t c = 0;
    for (int32_t i = 0; i < (n & 31); i++) {
        c = (uint8_t)(dt_crc_table[(c ^ p[i]) & 15] ^ (c >> 4));
        c = (uint8_t)(dt_crc_table[(c ^ (p[i] >> 4)) & 15] ^ (c >> 4));
    }
    return c;
}
T1 const int32_t *dg_table_ptr(int32_t i) { return &dt_table[i & 7]; }
