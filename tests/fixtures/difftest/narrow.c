/* Every XMM argument register read whole (Microsoft x64 positional,
   System V xmm7 and a float after eight doubles), narrow integer
   registers read whole, and narrow integer and bool parameters and
   results read as their values. Also built by GCC, and run with the
   arguments not extended. */
/* t1-gcc */
/* t1-raw */
/* t1-plt */
#include "t1corpus.h"

/* t1-types */
struct narrow_unused { int32_t a; };
/* t1-types-end */

T1_NOINLINE T1 int64_t l_w4(int64_t a, int64_t b, int64_t c, float d) {
    int64_t r; __asm__("movmskps %1, %k0" : "=r"(r) : "x"(d)); return r + a - b + c;
}
T1_NOINLINE T1 int64_t l_x7(double x0, double x1, double x2, double x3, double x4, double x5, double x6, float f7) {
    int64_t r; __asm__("movmskps %1, %k0" : "=r"(r) : "x"(f7)); return r + (int64_t)(x0 + x6);
}
T1_NOINLINE T1 int64_t l_d2(double a, double b) {
    int64_t r; __asm__("movmskpd %1, %k0" : "=r"(r) : "x"(b)); return r * 3 + (int64_t)a;
}
T1_NOINLINE T1 int64_t l_hi(float a, double b) {
    int64_t r, s; __asm__("pextrq $1, %2, %0\n pextrq $1, %3, %1" : "=&r"(r), "=&r"(s) : "x"(a), "x"(b)); return r ^ s;
}
T1_NOINLINE T1 int64_t l_p9(double x1, double x2, double x3, double x4, double x5, double x6, double x7, double x8,
                            float p9) {
    int64_t r; __asm__("movmskps %1, %k0" : "=r"(r) : "x"(p9)); return r + (int64_t)x8;
}
#ifdef _WIN32
#define R1 "%%rcx"
#define R2 "%%rdx"
#else
#define R1 "%%rdi"
#define R2 "%%rsi"
#endif
T1_NOINLINE T1 int64_t w_i8(int8_t c) { int64_t r; __asm__("mov " R1 ", %0" : "=r"(r)); return r + c; }
T1_NOINLINE T1 int64_t w_u16(int64_t a, uint16_t h) { int64_t r; __asm__("mov " R2 ", %0" : "=r"(r)); return r ^ h ^ a; }
T1_NOINLINE T1 int64_t w_b(_Bool b) { int64_t r; __asm__("mov " R1 ", %0" : "=r"(r)); return r + b; }
T1_NOINLINE T1 int64_t n_i8(int8_t c, float f) { return c * 3 + (int64_t)f; }
T1_NOINLINE T1 int64_t n_u16(uint16_t h, double d) { return (int64_t)h * 7 - (int64_t)d; }
T1_NOINLINE T1 int64_t n_i32(int32_t v, float f) { return (int64_t)v * 5 + (int64_t)(f * 2.0f); }
T1_NOINLINE T1 int64_t n_bool(_Bool b, double d) { return b ? (int64_t)d : -(int64_t)d; }
T1_NOINLINE T1 int32_t r_i32(int8_t c, float f) { return c * -3 + (int32_t)f; }
T1_NOINLINE T1 uint16_t r_u16(uint16_t h, float f) { return (uint16_t)(h * 3 + (uint16_t)f); }
T1_NOINLINE T1 _Bool r_bool(int32_t v, float f) { return v > (int32_t)f; }
T1_NOINLINE T1 float r_flt(int8_t c, float f) { return f * c; }
