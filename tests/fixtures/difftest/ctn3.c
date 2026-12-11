/* A conditional tail jump to a floating-point callee whose other exit
 * returns the floating-point parameter unchanged in XMM0 (nothing writes
 * it), written as naked functions. Each body is what cl /O2 produces for
 * the C in the comment above it (registers adapted to System V on linux). */
#include "t1corpus.h"

T1_NOINLINE T1 double cn3_gd(double a) { return a * 3.0; }
T1_NOINLINE T1 float cn3_gf(float a) { return a * 3.0f; }
T1_NOINLINE T1 int32_t cn3_gi(int32_t a) { return a * 3; }

#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
#if defined(_WIN32)
#define AX "edx"
#else
#define AX "edi"
#endif
/* double cn3_pass_d(double a, int32_t m) { if (m > 3) return cn3_gd(a); return a; } */
T1_NOINLINE T1 double cn3_pass_d(double a, int32_t m) {
    __asm__(".intel_syntax noprefix\n"
            "cmp " AX ", 3\n"
            "jg cn3_gd\n"
            "ret\n"
            ".att_syntax");
}
/* float cn3_pass_f(float a, int32_t m) { if (m > 3) return cn3_gf(a); return a; } */
T1_NOINLINE T1 float cn3_pass_f(float a, int32_t m) {
    __asm__(".intel_syntax noprefix\n"
            "cmp " AX ", 3\n"
            "jg cn3_gf\n"
            "ret\n"
            ".att_syntax");
}
/* double cn3_pass_d2(double a, int32_t m) { if (m > 3) return a; return cn3_gd(a); } */
T1_NOINLINE T1 double cn3_pass_d2(double a, int32_t m) {
    __asm__(".intel_syntax noprefix\n"
            "cmp " AX ", 3\n"
            "jle cn3_gd\n"
            "ret\n"
            ".att_syntax");
}
