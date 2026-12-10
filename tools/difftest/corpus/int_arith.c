/* Integer arithmetic at every width: promotions of narrow types, signed
 * and unsigned division and remainder (by variables, constants and powers
 * of two), shifts with masked counts, rotates, extensions, mixed
 * signed/unsigned comparisons, overflow checks and bit counts. Signed
 * overflow is avoided by computing in unsigned types; divisions exclude
 * zero and INT_MIN / -1. */
#include "t1corpus.h"

T1 int32_t ia_add8(int8_t a, int8_t b) { return a + b; }
T1 uint8_t ia_add8_wrap(uint8_t a, uint8_t b) { return (uint8_t)(a + b); }
T1 int8_t ia_sub8_wrap(int8_t a, int8_t b) { return (int8_t)(uint8_t)((uint8_t)a - (uint8_t)b); }
T1 int32_t ia_mul16(int16_t a, int16_t b) { return a * b; }
T1 uint16_t ia_mul16_wrap(uint16_t a, uint16_t b) { return (uint16_t)((uint32_t)a * b); }
T1 int64_t ia_mul_wide(int32_t a, int32_t b) { return (int64_t)a * b; }
T1 uint64_t ia_mul_uwide(uint32_t a, uint32_t b) { return (uint64_t)a * b; }
T1 uint64_t ia_mulhi_u(uint64_t a, uint64_t b) { return (uint64_t)(((unsigned __int128)a * b) >> 64); }
T1 int64_t ia_mulhi_s(int64_t a, int64_t b) { return (int64_t)(((__int128)a * b) >> 64); }
T1 int32_t ia_add_wrap32(int32_t a, int32_t b) { return (int32_t)((uint32_t)a + (uint32_t)b); }
T1 int64_t ia_sub_wrap64(int64_t a, int64_t b) { return (int64_t)((uint64_t)a - (uint64_t)b); }
T1 int32_t ia_neg_wrap(int32_t a) { return (int32_t)(0u - (uint32_t)a); }
T1 int32_t ia_abs(int32_t a) { return a < 0 ? (int32_t)(0u - (uint32_t)a) : a; }
T1 uint32_t ia_uabs(int32_t a) { return a < 0 ? 0u - (uint32_t)a : (uint32_t)a; }

T1 int32_t ia_div_s32(int32_t a, int32_t b) {
    if (b == 0 || (a == INT32_MIN && b == -1)) return 0x1234;
    return a / b;
}
T1 int32_t ia_rem_s32(int32_t a, int32_t b) {
    if (b == 0 || (a == INT32_MIN && b == -1)) return 0x4321;
    return a % b;
}
T1 uint32_t ia_div_u32(uint32_t a, uint32_t b) { return b ? a / b : 5; }
T1 uint32_t ia_rem_u32(uint32_t a, uint32_t b) { return b ? a % b : 6; }
T1 int64_t ia_div_s64(int64_t a, int64_t b) {
    if (b == 0 || (a == INT64_MIN && b == -1)) return 7;
    return a / b;
}
T1 int64_t ia_rem_s64(int64_t a, int64_t b) {
    if (b == 0 || (a == INT64_MIN && b == -1)) return 8;
    return a % b;
}
T1 uint64_t ia_div_u64(uint64_t a, uint64_t b) { return b ? a / b : 9; }
T1 int16_t ia_div_s16(int16_t a, int16_t b) { return b ? (int16_t)(a / b) : 10; }
T1 int8_t ia_rem_s8(int8_t a, int8_t b) { return b ? (int8_t)(a % b) : 11; }

/* Division by constants: magic multiplications, rounding toward zero. */
T1 int32_t ia_div_by_7(int32_t a) { return a / 7; }
T1 int32_t ia_div_by_minus_3(int32_t a) { return a / -3; }
T1 int32_t ia_div_by_8(int32_t a) { return a / 8; }
T1 int32_t ia_rem_by_8(int32_t a) { return a % 8; }
T1 int64_t ia_div_by_1000(int64_t a) { return a / 1000; }
T1 int64_t ia_rem_by_10(int64_t a) { return a % 10; }
T1 uint32_t ia_udiv_by_10(uint32_t a) { return a / 10; }
T1 uint64_t ia_udiv_by_7(uint64_t a) { return a / 7; }
T1 uint32_t ia_urem_by_6(uint32_t a) { return a % 6; }
T1 int32_t ia_div_by_minus_16(int32_t a) { return a / -16; }
T1 int16_t ia_div16_by_5(int16_t a) { return (int16_t)(a / 5); }

/* Shifts: counts masked to the width; arithmetic shifts of negatives. */
T1 int32_t ia_sar(int32_t a, int32_t n) { return a >> (n & 31); }
T1 uint32_t ia_shr(uint32_t a, int32_t n) { return a >> (n & 31); }
T1 uint32_t ia_shl(uint32_t a, int32_t n) { return a << (n & 31); }
T1 int64_t ia_sar64(int64_t a, uint8_t n) { return a >> (n & 63); }
T1 uint64_t ia_shl64(uint64_t a, uint32_t n) { return a << (n & 63); }
T1 int32_t ia_sar_const(int32_t a) { return a >> 5; }
T1 int8_t ia_sar8(int8_t a, int32_t n) { return (int8_t)(a >> (n & 7)); }
T1 uint16_t ia_shr16(uint16_t a, int32_t n) { return (uint16_t)(a >> (n & 15)); }
T1 uint32_t ia_rotl(uint32_t a, int32_t n) { return (a << (n & 31)) | (a >> ((32 - n) & 31)); }
T1 uint64_t ia_rotr64(uint64_t a, int32_t n) { return (a >> (n & 63)) | (a << ((64 - n) & 63)); }
T1 uint8_t ia_rotl8(uint8_t a, int32_t n) { return (uint8_t)((a << (n & 7)) | (a >> ((8 - n) & 7))); }
T1 uint32_t ia_shl_by_byte(uint32_t a, uint8_t n) { return n < 32 ? a << n : 0; }

/* Extensions and truncations. */
T1 int64_t ia_sext8(int8_t a) { return a; }
T1 int64_t ia_sext16(int16_t a) { return a; }
T1 int64_t ia_sext32(int32_t a) { return a; }
T1 uint64_t ia_zext32(uint32_t a) { return a; }
T1 int32_t ia_trunc_sext(int64_t a) { return (int8_t)a; }
T1 uint32_t ia_trunc_zext(uint64_t a) { return (uint16_t)a; }
T1 int64_t ia_u32_to_i64(uint32_t a) { return (int64_t)(int32_t)a; }
T1 uint64_t ia_i32_to_u64(int32_t a) { return (uint64_t)a; }

/* Mixed signed and unsigned comparisons. */
T1 int32_t ia_cmp_su(int32_t a, uint32_t b) { return (uint32_t)a < b; }
T1 int32_t ia_cmp_s(int32_t a, int32_t b) { return a < b; }
T1 int32_t ia_cmp_u64(uint64_t a, uint64_t b) { return a <= b; }
T1 int32_t ia_cmp_s64(int64_t a, int64_t b) { return a > b; }
T1 int32_t ia_cmp_s8(int8_t a, int8_t b) { return a >= b; }
T1 int32_t ia_cmp_u16(uint16_t a, uint16_t b) { return a > b; }
T1 int32_t ia_cmp_neg_one(int32_t a) { return a > -1; }
T1 int32_t ia_cmp_ugt_minus(uint32_t a) { return a > 0xfffffff0u; }
T1 int32_t ia_sign3(int64_t a) { return (a > 0) - (a < 0); }
T1 int32_t ia_cmp3(int32_t a, int32_t b) { return (a > b) - (a < b); }
T1 int32_t ia_cmp3u(uint32_t a, uint32_t b) { return (a > b) - (a < b); }
T1 int32_t ia_in_range(int32_t a) { return a >= -5 && a <= 10; }
T1 int32_t ia_in_range_u(uint32_t a) { return a - 10u < 20u; }

T1 int32_t ia_min(int32_t a, int32_t b) { return a < b ? a : b; }
T1 uint32_t ia_umax(uint32_t a, uint32_t b) { return a > b ? a : b; }
T1 int64_t ia_clamp(int64_t a, int64_t lo, int64_t hi) {
    if (lo > hi) return 0;
    return a < lo ? lo : a > hi ? hi : a;
}

/* Overflow checks. */
T1 int32_t ia_add_overflows(int32_t a, int32_t b) {
    int32_t r;
    return __builtin_add_overflow(a, b, &r);
}
T1 int32_t ia_mul_overflows(int32_t a, int32_t b) {
    int32_t r;
    return __builtin_mul_overflow(a, b, &r) ? -1 : r;
}
T1 uint32_t ia_uadd_sat(uint32_t a, uint32_t b) {
    uint32_t r = a + b;
    return r < a ? 0xffffffffu : r;
}
T1 int32_t ia_sadd_sat(int32_t a, int32_t b) {
    int32_t r;
    if (__builtin_add_overflow(a, b, &r)) return a < 0 ? INT32_MIN : INT32_MAX;
    return r;
}
T1 uint64_t ia_add_carry(uint64_t a, uint64_t b, uint64_t c, uint64_t d) {
    uint64_t lo = a + c;
    uint64_t hi = b + d + (lo < a);
    return hi ^ lo;
}
T1 int32_t ia_sub_borrow(uint32_t a, uint32_t b) { return a < b ? -1 : (int32_t)(a - b); }

/* Bit counts and tricks. */
T1 int32_t ia_popcount(uint64_t a) { return __builtin_popcountll(a); }
T1 int32_t ia_clz(uint32_t a) { return a ? __builtin_clz(a) : 32; }
T1 int32_t ia_ctz64(uint64_t a) { return a ? __builtin_ctzll(a) : 64; }
T1 uint32_t ia_bswap(uint32_t a) { return __builtin_bswap32(a); }
T1 uint16_t ia_bswap16(uint16_t a) { return __builtin_bswap16(a); }
T1 uint32_t ia_lowest_bit(uint32_t a) { return a & (0u - a); }
T1 int32_t ia_is_pow2(uint64_t a) { return a && !(a & (a - 1)); }
T1 uint32_t ia_parity(uint32_t a) { return (uint32_t)__builtin_parity(a); }
T1 uint32_t ia_bitfield(uint32_t a) { return (a >> 7) & 0x1f; }
T1 int32_t ia_sbitfield(int32_t a) { return (int32_t)((uint32_t)a << 9) >> 26; }
T1 uint64_t ia_mask_select(uint64_t m, uint64_t a, uint64_t b) { return (a & m) | (b & ~m); }

/* Booleans and narrow results. */
T1 _Bool ia_bool_and(int32_t a, int32_t b) { return a && b; }
T1 _Bool ia_bool_xor(_Bool a, _Bool b) { return a != b; }
T1 uint8_t ia_char_add(uint8_t a, int8_t b) { return (uint8_t)(a + b * 3); }
T1 int16_t ia_short_mix(int16_t a, uint8_t b) { return (int16_t)(a ^ (b << 4)); }
T1 int32_t ia_bool_count(_Bool a, _Bool b, _Bool c) { return a + b + c; }
