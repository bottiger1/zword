/* Ordinary calls (not jumps) whose stack arguments are written with
 * 128-bit stores, or are floating-point: plain C, and naked bodies of the
 * shapes compilers emit for Windows x64 (registers adapted to System V on
 * linux, where the first six integer arguments travel in registers). */
#include "t1corpus.h"

T1_NOINLINE T1 int64_t wd_s8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g + 8 * h;
}
T1_NOINLINE T1 int64_t wd_s7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    return a + 2 * b + 3 * c + 4 * d + 5 * e + 6 * f + 7 * g;
}
T1_NOINLINE T1 double wd_sf(int64_t a, int64_t b, int64_t c, int64_t d, float e, double f) {
    return (double)(a + b - c + d) + (double)e * 0.5 + f;
}

/* Plain C: the stack arguments swapped, a pair of zeros, a float and a
 * double, each to a call whose result is changed after it. */
T1 int64_t wd_swap8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    return wd_s8(a, b, c, d, e, f, h, g) + 1;
}
T1 int64_t wd_zeros(int64_t a, int64_t b, int64_t c, int64_t d) {
    return wd_s8(a, b, c, d, 0, 0, 0, 0) * 3;
}
T1 int64_t wd_pairs(int64_t a, int64_t b, int64_t c, int64_t d) {
    return wd_s8(a, b, c, d, a, b, c, d) - 1;
}
T1 double wd_floats(int64_t a, int64_t b, float e, double f) {
    return wd_sf(a, b, a, b, e, f) * 2.0;
}

#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
#if defined(_WIN32)
/* int64_t wd_zero2(a, b, c, d) { return wd_s7(a, b, c, d, 0, 0, 5) + 1; }:
 * slots 5 and 6 cleared by one aligned 128-bit store. */
T1_NOINLINE T1 int64_t wd_zero2(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "xorps xmm4, xmm4\n"
            "movaps xmmword ptr [rsp + 0x20], xmm4\n"
            "mov qword ptr [rsp + 0x30], 5\n"
            "call wd_s7\n"
            "add rax, 1\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* int64_t wd_regs2(a, b, c, d) { return wd_s7(a, b, c, d, a, b, c) + 1; }:
 * slots 5 and 6 from registers in one 128-bit store. */
T1_NOINLINE T1 int64_t wd_regs2(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "mov qword ptr [rsp + 0x30], r8\n"
            "call wd_s7\n"
            "add rax, 1\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* int64_t wd_copy2(a, b, c, d, e, f) { return wd_s7(a, b, c, d, e, f, 9) + 1; }:
 * slots 5 and 6 copied from the caller's own by one 128-bit load and store. */
T1_NOINLINE T1 int64_t wd_copy2(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movups xmm4, xmmword ptr [rsp + 0x70]\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "mov qword ptr [rsp + 0x30], 9\n"
            "call wd_s7\n"
            "add rax, 1\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
#else
/* int64_t wd_zero2(a, b, c, d) { return wd_s8(a, b, c, d, 0, 0, 0, 5) + 1; }:
 * the 7th argument and the stack slot below the 8th cleared by one 128-bit
 * store. */
T1_NOINLINE T1 int64_t wd_zero2(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "xorps xmm0, xmm0\n"
            "movaps xmmword ptr [rsp], xmm0\n"
            "mov qword ptr [rsp + 8], 5\n"
            "xor r8d, r8d\n"
            "xor r9d, r9d\n"
            "call wd_s8\n"
            "add rax, 1\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* int64_t wd_regs2(a, b, c, d) { return wd_s8(a, b, c, d, a, b, a, b) + 1; }:
 * the two stack arguments from registers in one 128-bit store. */
T1_NOINLINE T1 int64_t wd_regs2(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "movq xmm0, rdi\n"
            "movq xmm1, rsi\n"
            "punpcklqdq xmm0, xmm1\n"
            "movaps xmmword ptr [rsp], xmm0\n"
            "mov r8, rdi\n"
            "mov r9, rsi\n"
            "call wd_s8\n"
            "add rax, 1\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
#endif
