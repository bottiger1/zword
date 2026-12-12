/* Narrow integer and bool parameters (signed and unsigned 8 and 16 bits,
   _Bool) where clang reads the 32-bit extension the System V caller made
   and GCC re-extends from the byte or word: handed on unchanged to another
   function (p_), used at 64 bits (x_), compared (c_), stored (s_), mixed
   with a 32-bit parameter (m_), several in one function (k_), as an index
   (a_), and narrow and bool results (r_). Also built by GCC, and run with
   the arguments not extended. */
/* t1-gcc */
/* t1-raw */
/* t1-plt */
#include "t1corpus.h"

/* t1-types */
struct narrowpass_unused { int32_t a; };
/* t1-types-end */

T1_NOINLINE T1 int64_t q_i8(int8_t c) { return (int64_t)c * 1000 + 7; }
T1_NOINLINE T1 int64_t q_u8(uint8_t c) { return (int64_t)c * 1000 + 7; }
T1_NOINLINE T1 int64_t q_i16(int16_t h) { return (int64_t)h * 1000 + 7; }
T1_NOINLINE T1 int64_t q_u16(uint16_t h) { return (int64_t)h * 1000 + 7; }
T1_NOINLINE T1 int64_t q_b(_Bool b) { return b ? 11 : 22; }
T1_NOINLINE T1 int64_t p_i8(int8_t c) { return q_i8(c) + 1; }
T1_NOINLINE T1 int64_t p_u8(uint8_t c) { return q_u8(c) + 1; }
T1_NOINLINE T1 int64_t p_i16(int16_t h) { return q_i16(h) + 1; }
T1_NOINLINE T1 int64_t p_u16(uint16_t h) { return q_u16(h) + 1; }
T1_NOINLINE T1 int64_t p_b(_Bool b) { return q_b(b) + 1; }
T1_NOINLINE T1 int64_t p_bn(_Bool b) { return q_b(!b) + 2; }
T1_NOINLINE T1 int64_t x_i8(int8_t c) { return (int64_t)c << 20; }
T1_NOINLINE T1 int64_t x_u8(uint8_t c) { return (int64_t)c << 20; }
T1_NOINLINE T1 int64_t x_i16(int16_t h) { return (int64_t)h * 0x10001; }
T1_NOINLINE T1 uint64_t x_u16(uint16_t h) { return (uint64_t)h * 0x10001; }
T1_NOINLINE T1 int64_t x_b(_Bool b) { return (int64_t)b << 40; }
T1_NOINLINE T1 int32_t c_i8(int8_t c) { return c < -5; }
T1_NOINLINE T1 int32_t c_u8(uint8_t c) { return c > 200; }
T1_NOINLINE T1 int32_t c_i16(int16_t h, int16_t g) { return h < g; }
T1_NOINLINE T1 int32_t c_u16(uint16_t h, uint16_t g) { return h == g; }
T1_NOINLINE T1 int32_t c_b(_Bool b, _Bool d) { return b == d; }
T1_NOINLINE T1 void s_i8(int64_t *p, int8_t c) { p[0] = c; p[1] = (uint8_t)c; }
T1_NOINLINE T1 void s_u16(int64_t *p, uint16_t h) { p[0] = h; p[1] = (int16_t)h; }
T1_NOINLINE T1 int64_t m_i8(int32_t v, int8_t c) { return (int64_t)v + c; }
T1_NOINLINE T1 int64_t m_u16(uint32_t v, uint16_t h) { return (int64_t)(v ^ h); }
T1_NOINLINE T1 int64_t k_mix(int8_t a, uint8_t b, int16_t c, uint16_t d, _Bool e) {
    return ((int64_t)a << 48) ^ ((int64_t)b << 32) ^ ((int64_t)c << 16) ^ d ^ ((int64_t)e << 60);
}
T1_NOINLINE T1 int32_t k_sum(int8_t a, int8_t b, int8_t c, int8_t d, int8_t e, int8_t f, int8_t g) {
    return a + b * 3 + c * 5 + d * 7 + e * 11 + f * 13 + g * 17;
}
T1_NOINLINE T1 int64_t a_i8(const int64_t *p, int8_t c) { return p[c]; }
T1_NOINLINE T1 int64_t a_u8(const int64_t *p, uint8_t c) { return p[c & 63]; }
T1_NOINLINE T1 int8_t r_i8(int8_t c, int8_t d) { return (int8_t)(c * d + 3); }
T1_NOINLINE T1 uint8_t r_u8(uint8_t c) { return (uint8_t)(c >> 1 | 0x80); }
T1_NOINLINE T1 _Bool r_b(int64_t v, int8_t c) { return v > c; }
T1_NOINLINE T1 _Bool r_bb(_Bool a, _Bool b) { return a ^ b; }
