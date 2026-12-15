/* The sign-bit masks MOVMSKPD, MOVMSKPS and PMOVMSKB gather, of a vector
 * whose lanes all hold one value, so that a negative argument sets every
 * bit of the mask. Written as naked functions: each body is what a compiler
 * emits for the C in the comment above it. */
#include "t1corpus.h"

/* Constants the MSVC bodies below read, as cl places them in .rdata. */
__attribute__((used)) static const double mk_k3 = 3.0;
__attribute__((used)) static const double mk_k1 = 1.0;
__attribute__((used)) static const double mk_k10000 = 10000.0;
__attribute__((used)) static const double mk_khalf = 0.5;

#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
#if defined(_WIN32)
#define X1 "rcx"
#define X2 "rdx"
#else
#define X1 "rdi"
#define X2 "rdi"
#endif
/* int32_t mk_pd(double a) { return _mm_movemask_pd(_mm_set1_pd(a)); } */
T1_NOINLINE T1 int32_t mk_pd(double a) {
    __asm__(".intel_syntax noprefix\n"
            "unpcklpd xmm0, xmm0\n"
            "movmskpd eax, xmm0\n"
            "ret\n"
            ".att_syntax");
}
/* int32_t mk_ps(float a) { return _mm_movemask_ps(_mm_set1_ps(a)); } */
T1_NOINLINE T1 int32_t mk_ps(float a) {
    __asm__(".intel_syntax noprefix\n"
            "shufps xmm0, xmm0, 0\n"
            "movmskps eax, xmm0\n"
            "ret\n"
            ".att_syntax");
}
/* int32_t mk_epi8(int64_t x) { return _mm_movemask_epi8(_mm_set1_epi64x(x)); } */
T1_NOINLINE T1 int32_t mk_epi8(int64_t x) {
    __asm__(".intel_syntax noprefix\n"
            "movq xmm0, " X1 "\n"
            "punpcklqdq xmm0, xmm0\n"
            "pmovmskb eax, xmm0\n"
            "ret\n"
            ".att_syntax");
}
/* int64_t mk_pd_sub(double a, int64_t n) { return n - _mm_movemask_pd(_mm_set1_pd(a)); } */
T1_NOINLINE T1 int64_t mk_pd_sub(double a, int64_t n) {
    __asm__(".intel_syntax noprefix\n"
            "unpcklpd xmm0, xmm0\n"
            "movmskpd ecx, xmm0\n"
            "mov rax, " X2 "\n"
            "sub rax, rcx\n"
            "ret\n"
            ".att_syntax");
}
/* int32_t mk_ps_shift(float a) { return _mm_movemask_ps(_mm_set1_ps(a)) << 2 | 1; } */
T1_NOINLINE T1 int32_t mk_ps_shift(float a) {
    __asm__(".intel_syntax noprefix\n"
            "shufps xmm0, xmm0, 0\n"
            "movmskps eax, xmm0\n"
            "shl eax, 2\n"
            "or eax, 1\n"
            "ret\n"
            ".att_syntax");
}

/* The bodies below are what MSVC cl 19.50 /O2 emits for the C above each. */
/* int32_t mk_unpck(double x) { __m128d v = _mm_set_sd(x * 3.0);
   return _mm_movemask_pd(_mm_unpacklo_pd(v, v)); } */
T1_NOINLINE T1 int32_t mk_unpck(double x) {
    __asm__(".intel_syntax noprefix\n"
            "mulsd xmm0, qword ptr [rip + mk_k3]\n"
            "xorps xmm1, xmm1\n"
            "movsd xmm1, xmm0\n"
            "unpcklpd xmm1, xmm1\n"
            "movmskpd eax, xmm1\n"
            "ret\n"
            ".att_syntax");
}
/* int32_t mk_shuf(double x, double y) { __m128d v = _mm_set_sd(x * y);
   v = _mm_shuffle_pd(v, v, 0); return _mm_movemask_pd(v) * 7 + 1; } */
T1_NOINLINE T1 int32_t mk_shuf(double x, double y) {
    __asm__(".intel_syntax noprefix\n"
            "xorps xmm2, xmm2\n"
            "mulsd xmm0, xmm1\n"
            "movsd xmm2, xmm0\n"
            "shufpd xmm2, xmm2, 0\n"
            "movmskpd eax, xmm2\n"
            "imul eax, eax, 7\n"
            "inc eax\n"
            "ret\n"
            ".att_syntax");
}
/* int32_t mk_dup(double x) { __m128d v = _mm_set_sd(x - 1.0);
   return _mm_movemask_pd(_mm_movedup_pd(v)) << 4; } */
T1_NOINLINE T1 int32_t mk_dup(double x) {
    __asm__(".intel_syntax noprefix\n"
            "subsd xmm0, qword ptr [rip + mk_k1]\n"
            "xorps xmm1, xmm1\n"
            "movsd xmm1, xmm0\n"
            "movddup xmm0, xmm1\n"
            "movmskpd eax, xmm0\n"
            "shl eax, 4\n"
            "ret\n"
            ".att_syntax");
}
/* int64_t mk_round(double x) { double y = x * 10000.0 + 0.5; int64_t i = (int64_t)y;
   if (i != INT64_MIN && (double)i != y) { __m128d v = _mm_set_sd(y);
   i -= _mm_movemask_pd(_mm_unpacklo_pd(v, v)); } return i; } */
T1_NOINLINE T1 int64_t mk_round(double x) {
    __asm__(".intel_syntax noprefix\n"
            "movaps xmm1, xmm0\n"
            "movabs rcx, 0x8000000000000000\n"
            "mulsd xmm1, qword ptr [rip + mk_k10000]\n"
            "addsd xmm1, qword ptr [rip + mk_khalf]\n"
            "cvttsd2si rax, xmm1\n"
            "cmp rax, rcx\n"
            "je 1f\n"
            "xorps xmm0, xmm0\n"
            "cvtsi2sd xmm0, rax\n"
            "ucomisd xmm0, xmm1\n"
            "jp 2f\n"
            "je 1f\n"
            "2:\n"
            "xorps xmm0, xmm0\n"
            "movsd xmm0, xmm1\n"
            "unpcklpd xmm0, xmm0\n"
            "movmskpd edx, xmm0\n"
            "sub rax, rdx\n"
            "1:\n"
            "ret\n"
            ".att_syntax");
}
