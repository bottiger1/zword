/* Conditional tail jumps as MSVC emits them, written as naked functions so
 * the harness runs them natively on both targets. Each body is what cl /O2
 * produces for the C in the comment above it (registers adapted to System
 * V on linux): a jump to a callee that takes or returns floating point, or
 * takes stack arguments. */
#include "t1corpus.h"

T1_NOINLINE T1 double cn_fd(double a, int32_t x) { return a * 0.5 + x; }
T1_NOINLINE T1 float cn_ff(const float *p) { return p[0] * 0.5f + p[1]; }
T1_NOINLINE T1 float cn_fa(float a) { return a * 3.0f; }
T1_NOINLINE T1 float cn_fb(float a) { return a - 1.0f; }
T1_NOINLINE T1 int64_t cn_s7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7;
}
T1_NOINLINE T1 int32_t cn_g(int32_t x, int32_t y) { return x * 3 + y; }

/* The harness reads `T1_NOINLINE T1 <type> <name>(...) {`: naked from here. */
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))

#if defined(_WIN32)
#define A1 "ecx"
#define A2 "edx"
#define P1 "rcx"
#else
#define A1 "edi"
#define A2 "esi"
#define P1 "rdi"
#endif
/* The integer argument that follows a floating-point one. */
#if defined(_WIN32)
#define AX "edx"
#else
#define AX "edi"
#endif

/* double cn_fpass(double a, int32_t x) { if (x > 5) return cn_fd(a, x); return a * 2; } */
T1_NOINLINE T1 double cn_fpass(double a, int32_t x) {
    __asm__(".intel_syntax noprefix\n"
            "cmp " AX ", 5\n"
            "jg cn_fd\n"
            "addsd xmm0, xmm0\n"
            "ret\n"
            ".att_syntax");
}
/* float cn_fz(const float *p) { if (p[2] > 0) return cn_ff(p); return 0; } */
T1_NOINLINE T1 float cn_fz(const float *p) {
    __asm__(".intel_syntax noprefix\n"
            "movss xmm0, dword ptr [" P1 " + 8]\n"
            "xorps xmm1, xmm1\n"
            "comiss xmm0, xmm1\n"
            "ja cn_ff\n"
            "xorps xmm0, xmm0\n"
            "ret\n"
            ".att_syntax");
}
/* float cn_fsel(float a, int32_t m) { if (m == 3) return cn_fa(a); return cn_fb(a); } */
T1_NOINLINE T1 float cn_fsel(float a, int32_t m) {
    __asm__(".intel_syntax noprefix\n"
            "cmp " AX ", 3\n"
            "je cn_fa\n"
            "jmp cn_fb\n"
            ".att_syntax");
}
/* int32_t cn_basic(int32_t x, int32_t y) { if (x > 5) return cn_g(x, y); return y - 1; } */
T1_NOINLINE T1 int32_t cn_basic(int32_t x, int32_t y) {
    __asm__(".intel_syntax noprefix\n"
            "cmp " A1 ", 5\n"
            "jg cn_g\n"
#if defined(_WIN32)
            "lea eax, [rdx - 1]\n"
#else
            "lea eax, [rsi - 1]\n"
#endif
            "ret\n"
            ".att_syntax");
}
#if defined(_WIN32)
/* int64_t cn_s7_pass(a..g) { if (a > 5) return cn_s7(a, ..., g); return g; } (Win64 only) */
T1_NOINLINE T1 int64_t cn_s7_pass(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    __asm__(".intel_syntax noprefix\n"
            "cmp rcx, 5\n"
            "jg cn_s7\n"
            "mov rax, qword ptr [rsp + 0x38]\n"
            "ret\n"
            ".att_syntax");
}
#endif
