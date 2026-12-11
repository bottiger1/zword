/* Tail calls that pass floating-point and stack arguments and return a
 * floating-point result, for tests/onecall.rs. The callers are naked so
 * that each body is exactly the jump shape a compiler emits for the C in
 * the comment above it; registers follow the target's convention. */
#include <stdint.h>

#if defined(_WIN32)
#define EXPORT __declspec(dllexport)
#define A1 "ecx"
#define A2 "edx"
#define P1 "rcx"
#define FX "edx" /* the integer argument after a double */
#else
#if defined(VIA_PLT)
/* Default visibility: a call or jump to another function of the image
 * goes through its PLT entry. */
#define EXPORT __attribute__((visibility("default")))
#else
#define EXPORT __attribute__((visibility("protected")))
#endif
#define A1 "edi"
#define A2 "esi"
#define P1 "rdi"
#define FX "edi"
#endif
#define CALLEE EXPORT __attribute__((noinline))
#define NAKED EXPORT __attribute__((naked))
#define ASM(body) __asm__(".intel_syntax noprefix\n" body ".att_syntax")

static volatile int64_t sink;

CALLEE double td(double a, int32_t x) { return a * 0.5 + x; }
CALLEE float tf(const float *p) { return p[0] * 0.5f + p[1]; }
CALLEE float tfa(float a) { return a * 3.0f; }
CALLEE float tfb(float a) { return a - 1.0f; }
CALLEE int64_t t7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    return a + b * 2 + c * 3 + d * 4 + e * 5 + f * 6 + g * 7;
}
CALLEE int32_t tg(int32_t x, int32_t y) { return x * 3 + y; }
CALLEE void touch(void) { sink = 1; }

/* double fpass(double a, int32_t x) { return td(a, x); } */
NAKED double fpass(double a, int32_t x) { ASM("jmp td\n"); }

/* double fcond(double a, int32_t x) { if (x > 5) return td(a, x); return a * 2; } */
NAKED double fcond(double a, int32_t x) {
    ASM("cmp " FX ", 5\n"
        "jg td\n"
        "addsd xmm0, xmm0\n"
        "ret\n");
}

/* float fz(const float *p) { if (p[2] > 0) return tf(p); return 0; } */
NAKED float fz(const float *p) {
    ASM("movss xmm0, dword ptr [" P1 " + 8]\n"
        "xorps xmm1, xmm1\n"
        "comiss xmm0, xmm1\n"
        "ja tf\n"
        "xorps xmm0, xmm0\n"
        "ret\n");
}

/* The same, with the zero compared before it is returned. */
NAKED float fzr(const float *p) {
    ASM("xorps xmm0, xmm0\n"
        "comiss xmm0, dword ptr [" P1 " + 8]\n"
        "jb tf\n"
        "ret\n");
}

/* float fsel(float a, int32_t m) { if (m == 3) return tfa(a); return tfb(a); } */
NAKED float fsel(float a, int32_t m) {
    ASM("cmp " FX ", 3\n"
        "je tfa\n"
        "jmp tfb\n");
}

/* int64_t s7pass(a, ..., g) { if (a > 5) return t7(a, ..., g); return g; } */
NAKED int64_t s7pass(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
#if defined(_WIN32)
    ASM("cmp rcx, 5\n"
        "jg t7\n"
        "mov rax, qword ptr [rsp + 0x38]\n"
        "ret\n");
#else
    ASM("cmp rdi, 5\n"
        "jg t7\n"
        "mov rax, qword ptr [rsp + 8]\n"
        "ret\n");
#endif
}

/* int64_t s7last(a, ..., g) { return t7(a, b, c, d, e, f, 9); }: the
 * function stores the last stack argument itself. */
NAKED int64_t s7last(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
#if defined(_WIN32)
    ASM("mov qword ptr [rsp + 0x38], 9\n"
        "jmp t7\n");
#else
    ASM("mov qword ptr [rsp + 8], 9\n"
        "jmp t7\n");
#endif
}

/* int64_t s7touch(a, ..., g) { hook(); return t7(a, ..., g); } with the
 * argument registers not kept across the call through a pointer: what they
 * hold at the jump is not known, so neither are the stack arguments'
 * positions. */
__attribute__((visibility("hidden"))) void (*volatile hook)(void) = touch;
NAKED int64_t s7touch(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    ASM("sub rsp, 0x28\n"
        "call qword ptr [rip + hook]\n"
        "add rsp, 0x28\n"
        "jmp t7\n");
}

/* int32_t ibasic(int32_t x, int32_t y) { if (x > 5) return tg(x, y); return y - 1; } */
NAKED int32_t ibasic(int32_t x, int32_t y) {
    ASM("cmp " A1 ", 5\n"
        "jg tg\n"
#if defined(_WIN32)
        "lea eax, [rdx - 1]\n"
#else
        "lea eax, [rsi - 1]\n"
#endif
        "ret\n");
}

/* int64_t s7frame(a, ..., g) { int64_t t[4]; keep(t, a); return t7(a, ..., g); }:
 * the jump is made after the frame is released. */
NAKED int64_t s7frame(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    ASM("sub rsp, 0x28\n"
        "mov qword ptr [rsp], " P1 "\n"
        "add rsp, 0x28\n"
        "jmp t7\n");
}

/* double passd(double a, int32_t m) { if (m > 3) return td(a, m); return a; }:
 * the return hands back the parameter, unchanged, in XMM0. */
NAKED double passd(double a, int32_t m) {
#if defined(_WIN32)
    ASM("cmp edx, 3\n"
#else
    ASM("cmp edi, 3\n"
#endif
        "jg td\n"
        "ret\n");
}

#if defined(_WIN32)
/* int64_t s7pair(a, ..., g) { return t7(a, b, c, d, a, b, g); }: slots 5
 * and 6 written by one 128-bit store. */
NAKED int64_t s7pair(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    ASM("movq xmm4, rcx\n"
        "movq xmm5, rdx\n"
        "punpcklqdq xmm4, xmm5\n"
        "movups xmmword ptr [rsp + 0x28], xmm4\n"
        "jmp t7\n");
}

/* int64_t s7straddle(a, ..., g) { return t7(a, b, c, d, b, f, g); }: the
 * 128-bit store also writes the home slot of r9. */
NAKED int64_t s7straddle(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    ASM("movq xmm4, rcx\n"
        "movq xmm5, rdx\n"
        "punpcklqdq xmm4, xmm5\n"
        "movups xmmword ptr [rsp + 0x20], xmm4\n"
        "jmp t7\n");
}
#endif

EXPORT int entry(void) { return 0; }
