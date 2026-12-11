/* Fixture: a callee that hands its stack arguments on by a tail
 * jump to a target it does not know (a wrapper that jumps through a
 * pointer it loads). The callee itself loads no stack slot. Win64. */
#include "t1corpus.h"

#if defined(_WIN32)
T1_NOINLINE T1 int64_t kk6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
T1 int64_t (*volatile gp)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = kk6;
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Tail jump through a pointer in data, b cleared on one path (a wrapper that clears an argument on one path). */
T1_NOINLINE T1 int64_t fw(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "cmp rcx, 100\n"
            "jne 1f\n"
            "xor edx, edx\n"
            "1:\n"
            "jmp qword ptr [rip + gp]\n"
            ".att_syntax");
}
/* fw(a, 1, c, d, b, c): slots 5 and 6 stored as registers. */
T1_NOINLINE T1 int64_t g_fw(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rdx\n"
            "mov qword ptr [rsp + 0x28], r8\n"
            "mov edx, 1\n"
            "call fw\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fw(a, 1, c, d, 0, 0): slots 5 and 6 stored as constants. */
T1_NOINLINE T1 int64_t g_fw0(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], 0\n"
            "mov qword ptr [rsp + 0x28], 0\n"
            "mov edx, 1\n"
            "call fw\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* A callee whose sixth argument is 32 bits wide: it reads only the low
 * half of its slot. */
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((noinline))
T1_NOINLINE T1 int64_t kd6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int32_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * (int64_t)f;
}
T1 int64_t (*volatile gpd)(int64_t, int64_t, int64_t, int64_t, int64_t, int32_t) = kd6;
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* fw's shape, jumping through gpd. */
T1_NOINLINE T1 int64_t fwd(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int32_t f) {
    __asm__(".intel_syntax noprefix\n"
            "cmp rcx, 100\n"
            "jne 1f\n"
            "xor edx, edx\n"
            "1:\n"
            "jmp qword ptr [rip + gpd]\n"
            ".att_syntax");
}
/* fwd(a, 1, c, d, 0, 7) with the sixth slot written as 32 bits: its high
 * half is whatever the slot held before. */
T1_NOINLINE T1 int64_t g_fwd(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], 0\n"
            "mov dword ptr [rsp + 0x28], 7\n"
            "mov edx, 1\n"
            "call fwd\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* kd6(a, 1, c, d, 0, 7) called directly, the sixth slot written as 32 bits. */
T1_NOINLINE T1 int64_t g_kd(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], 0\n"
            "mov dword ptr [rsp + 0x28], 7\n"
            "mov edx, 1\n"
            "call kd6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
#endif
