/* Fixture: callees that read only some of their stack argument
 * slots (hand-on rendering takes the callee's loaded slots). */
#include "t1corpus.h"

#if defined(_WIN32)
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Reads only its sixth argument: a + 2f. */
T1_NOINLINE T1 int64_t q6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 0x30]\n"
            "lea rax, [rcx + rax*2]\n"
            "ret\n"
            ".att_syntax");
}
/* Reads its fifth argument only when a > 0: a + 2e or a. */
T1_NOINLINE T1 int64_t q5c(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, rcx\n"
            "test rcx, rcx\n"
            "jle 1f\n"
            "mov r10, qword ptr [rsp + 0x28]\n"
            "lea rax, [rcx + r10*2]\n"
            "1:\n"
            "ret\n"
            ".att_syntax");
}
/* Reads its seventh argument only: a + 2g. */
T1_NOINLINE T1 int64_t q7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 0x38]\n"
            "lea rax, [rcx + rax*2]\n"
            "ret\n"
            ".att_syntax");
}
/* Stores only slot 6 (= b): q6 gives a + 2b. */
T1_NOINLINE T1 int64_t h_q6(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call q6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Stores slot 5 = c and 6 = b: q6 gives a + 2b. */
T1_NOINLINE T1 int64_t h_q6both(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], r8\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call q6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Stores slot 5 = b: q5c. */
T1_NOINLINE T1 int64_t h_q5c(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rdx\n"
            "call q5c\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Stores slot 7 = b (slots 5, 6 = c, d): q7 gives a + 2b. */
T1_NOINLINE T1 int64_t h_q7(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x58\n"
            "mov qword ptr [rsp + 0x20], r8\n"
            "mov qword ptr [rsp + 0x28], r9\n"
            "mov qword ptr [rsp + 0x30], rdx\n"
            "call q7\n"
            "add rsp, 0x58\n"
            "ret\n"
            ".att_syntax");
}
/* Stores only slot 7 = b: q7 gives a + 2b. */
T1_NOINLINE T1 int64_t h_q7only(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x58\n"
            "mov qword ptr [rsp + 0x30], rdx\n"
            "call q7\n"
            "add rsp, 0x58\n"
            "ret\n"
            ".att_syntax");
}
/* One 128-bit store of c:b into slots 5, 6: q6 gives a + 2b. */
T1_NOINLINE T1 int64_t h_q6x(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, r8\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call q6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Tail call of q6 with the caller's own slot 6 replaced by b: a + 2b. */
T1_NOINLINE T1 int64_t h_q6tail(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov qword ptr [rsp + 0x30], rdx\n"
            "jmp q6\n"
            ".att_syntax");
}
/* Tail call of q6 with slot 5 replaced by b; slot 6 is the caller's f: a + 2f. */
T1_NOINLINE T1 int64_t h_q6tail5(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "jmp q6\n"
            ".att_syntax");
}
#else
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Reads only its eighth argument: a + 2h. */
T1_NOINLINE T1 int64_t r8h(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 0x10]\n"
            "lea rax, [rdi + rax*2]\n"
            "ret\n"
            ".att_syntax");
}
/* Stores only h = b: a + 2b. */
T1_NOINLINE T1 int64_t t_r8h(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "call r8h\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* Pushes h = b and g = c: a + 2b. */
T1_NOINLINE T1 int64_t t_r8h_push(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdx\n"
            "call r8h\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* Tail call with the caller's own h replaced by b: a + 2b. */
T1_NOINLINE T1 int64_t t_r8h_tail(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "mov qword ptr [rsp + 0x10], rsi\n"
            "jmp r8h\n"
            ".att_syntax");
}
#endif
