/* SSE values read as scalars, vector results returned in xmm0, byte masks,
 * lane shifts by a register count, and x87 code that leaves the register
 * stack or the status word behind (written out in assembly). Built by
 * build.sh; never run. */
/* No C library: skip the header that declares _mm_malloc. */
#define __MM_MALLOC_H
#include <immintrin.h>

#define NOINLINE __attribute__((noinline, visibility("hidden")))

#ifdef _WIN32
#define A "rcx"
#define B "rdx"
#define OUT "rcx"
#else
#define A "rdi"
#define B "rsi"
#define OUT "rdi"
#endif

/* The low 64 bits of an integer vector, read as an integer. */
long long low_bits(__m128i a, __m128i b) { return _mm_cvtsi128_si64(_mm_add_epi32(a, b)) & 3; }

/* The same written out: a 64-bit mask, and the sum kept in memory too. */
__attribute__((naked)) long long low_bits_wide(__m128i *out, __m128i a, __m128i b) {
#ifdef _WIN32
    __asm__(".intel_syntax noprefix\n\t"
            "movdqa xmm0, xmmword ptr [rdx]\n\t"
            "paddd xmm0, xmmword ptr [r8]\n\t"
#else
    __asm__(".intel_syntax noprefix\n\t"
            "paddd xmm0, xmm1\n\t"
#endif
            "movq rax, xmm0\n\t"
            "movdqa xmmword ptr [" OUT "], xmm0\n\t"
            "and rax, 3\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* The low 32 bits of an integer vector, read as an integer. */
int low_word(__m128i a, __m128i b) { return _mm_cvtsi128_si32(_mm_sub_epi16(a, b)) + 7; }

/* A double read only by a conversion: the first parameter is XMM0. */
int truncate_sse(double d) { return (int)d; }

/* The same in a function with only VEX instructions. */
__attribute__((target("avx"))) int truncate_vex(double d) { return (int)d; }

/* A VEX packed conversion of the first parameter. */
__attribute__((target("avx"))) __m128 convert_vex(__m128i a) { return _mm_cvtepi32_ps(a); }

/* (double)x as MSVC writes it, with a packed conversion of the parameter:
 * VEX and legacy forms. */
__attribute__((naked)) double widen_vex(float x) {
    __asm__(".intel_syntax noprefix\n\t"
            "vcvtps2pd xmm0, xmm0\n\t"
            "ret\n\t"
            ".att_syntax");
}

__attribute__((naked)) double widen_sse(float x) {
    __asm__(".intel_syntax noprefix\n\t"
            "cvtps2pd xmm0, xmm0\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* The byte mask of a compare. */
int equal_bytes(__m128i a, __m128i b) { return _mm_movemask_epi8(_mm_cmpeq_epi8(a, b)); }

/* Lane shifts by a count in a register. */
__m128i shift_right(__m128i a, int n) { return _mm_srl_epi32(a, _mm_cvtsi32_si128(n)); }

__m128i shift_left(__m128i a, int n) { return _mm_sll_epi64(a, _mm_cvtsi32_si128(n)); }

__m128i shift_signed(__m128i a, int n) { return _mm_sra_epi16(a, _mm_cvtsi32_si128(n)); }

/* Shuffle results returned in XMM0: a vector its caller reads whole, and a
 * lane its caller reads alone. */
NOINLINE __m128 swap_pairs(__m128 a) { return _mm_shuffle_ps(a, a, 0xb1); }

NOINLINE float second_lane(__m128 a) { return _mm_cvtss_f32(_mm_shuffle_ps(a, a, 0x55)); }

__m128 use_pairs(__m128 a, __m128 b) { return _mm_add_ps(swap_pairs(a), b); }

float use_lane(__m128 a, float b) { return second_lane(a) * b; }

/* *a = fmodf(*a, *b), then a call through the pointer after *a that may
 * leave anything in ST0, and an integer result. */
__attribute__((naked)) int rem_then_call(float *a, float *b) {
    __asm__(".intel_syntax noprefix\n\t"
            "push rbx\n\t"
            "mov rbx, " A "\n\t"
            "fld dword ptr [" B "]\n\t"
            "fld dword ptr [" A "]\n\t"
            "1:\n\t"
            "fprem\n\t"
            "fnstsw ax\n\t"
            "test ah, 4\n\t"
            "jne 1b\n\t"
            "fstp st(1)\n\t"
            "fstp dword ptr [rbx]\n\t"
            "mov " A ", rbx\n\t"
            "call qword ptr [rbx + 8]\n\t"
            "xor eax, eax\n\t"
            "pop rbx\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* A callee that calls what the pointer after *p points to. */
NOINLINE void sink(float *p) { (*(void (**)(void))(p + 2))(); }

/* The same with a direct call on one path. */
__attribute__((naked)) int rem_then_sink(float *a, float *b) {
    __asm__(".intel_syntax noprefix\n\t"
            "push rbx\n\t"
            "mov rbx, " A "\n\t"
            "fld dword ptr [" B "]\n\t"
            "fld dword ptr [" A "]\n\t"
            "1:\n\t"
            "fprem\n\t"
            "fnstsw ax\n\t"
            "test ah, 4\n\t"
            "jne 1b\n\t"
            "fstp st(1)\n\t"
            "fstp dword ptr [rbx]\n\t"
            "cmp dword ptr [rbx + 4], 0\n\t"
            "je 2f\n\t"
            "mov " A ", rbx\n\t"
            "call sink\n\t"
            "2:\n\t"
            "xor eax, eax\n\t"
            "pop rbx\n\t"
            "ret\n\t"
            ".att_syntax");
}

/* fmodf(*a, *b) > c, with the status word still in AH. */
__attribute__((naked)) int rem_above(float *a, float *b, float c) {
    __asm__(".intel_syntax noprefix\n\t"
            "fld dword ptr [" B "]\n\t"
            "fld dword ptr [" A "]\n\t"
            "1:\n\t"
            "fprem\n\t"
            "fnstsw ax\n\t"
            "test ah, 4\n\t"
            "jne 1b\n\t"
            "fstp st(1)\n\t"
            "fstp dword ptr [" A "]\n\t"
            "movss xmm1, dword ptr [" A "]\n\t"
            "comiss xmm1, xmm2\n\t"
            "seta al\n\t"
            "ret\n\t"
            ".att_syntax");
}

#ifdef _WIN32
int entry(void) { return 1; }
#endif
