/* Fixture: aliasing stores on one path of a join (and straight-line
 * counterparts). Win64 kk6 / SysV kk8 as in argslots.c; setp(p) writes 9 to *p. */
#include "t1corpus.h"

#if defined(_WIN32)
T1_NOINLINE T1 int64_t kk6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
T1_NOINLINE T1 int64_t setp(int64_t *p) {
    __asm__(".intel_syntax noprefix\n"
            "mov qword ptr [rcx], 9\n"
            "xor eax, eax\n"
            "ret\n"
            ".att_syntax");
}
/* Both paths store a to slot 5; one path then writes d through a pointer to slot 5. */
T1_NOINLINE T1 int64_t j_alias_ptr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "test r9, r9\n"
            "jle 1f\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "lea r10, [rsp + 0x20]\n"
            "mov qword ptr [r10], r9\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "2:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* rbp frame; both paths store a to slot 5; one path then writes d to it through rbp. */
T1_NOINLINE T1 int64_t j_alias_rbp(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbp\n"
            "mov rbp, rsp\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "test r9, r9\n"
            "jle 1f\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rbp - 0x20], r9\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "2:\n"
            "call kk6\n"
            "add rsp, 0x40\n"
            "pop rbp\n"
            "ret\n"
            ".att_syntax");
}
/* Both paths store a to slot 5; one path passes its address to setp, which writes 9. */
T1_NOINLINE T1 int64_t j_alias_call(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "push r12\n"
            "sub rsp, 0x38\n"
            "mov rbx, rcx\n"
            "mov rsi, rdx\n"
            "mov rdi, r8\n"
            "mov r12, r9\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "test r9, r9\n"
            "jle 1f\n"
            "mov qword ptr [rsp + 0x20], rbx\n"
            "lea rcx, [rsp + 0x20]\n"
            "call setp\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], rbx\n"
            "2:\n"
            "mov rcx, rbx\n"
            "mov rdx, rsi\n"
            "mov r8, rdi\n"
            "mov r9, r12\n"
            "call kk6\n"
            "add rsp, 0x38\n"
            "pop r12\n"
            "pop rdi\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* Slots stored; setp(&slot 5) writes 9; then kk6 (e = 9). */
T1_NOINLINE T1 int64_t s_call(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "push r12\n"
            "sub rsp, 0x38\n"
            "mov rbx, rcx\n"
            "mov rsi, rdx\n"
            "mov rdi, r8\n"
            "mov r12, r9\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "mov qword ptr [rsp + 0x20], rbx\n"
            "lea rcx, [rsp + 0x20]\n"
            "call setp\n"
            "mov rcx, rbx\n"
            "mov rdx, rsi\n"
            "mov r8, rdi\n"
            "mov r9, r12\n"
            "call kk6\n"
            "add rsp, 0x38\n"
            "pop r12\n"
            "pop rdi\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* Slots stored; then d written to slot 5 through a pointer (straight line). */
T1_NOINLINE T1 int64_t s_ptr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "lea r10, [rsp + 0x20]\n"
            "mov qword ptr [r10], r9\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Both paths store a:b by one 128-bit store; one path then overwrites slot 5 or 6 by an indexed store. */
T1_NOINLINE T1 int64_t j_x_alias(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "test r9, r9\n"
            "jle 1f\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "mov rax, r8\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8 + 0x20], r9\n"
            "jmp 2f\n"
            "1:\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "2:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Three paths store a to slot 5; the middle one overwrites slot 6 by an indexed store at offset 0x18 + 8*(c&1) + 8. */
T1_NOINLINE T1 int64_t j_three(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "cmp r9, 1\n"
            "jl 1f\n"
            "je 3f\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "jmp 2f\n"
            "3:\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov rax, r8\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8 + 0x20], r9\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "2:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
#else
T1_NOINLINE T1 int64_t kk8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * g + 19 * h;
}
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Both paths store a to g; one path then overwrites g or h by an indexed store. */
T1_NOINLINE T1 int64_t sj_alias(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "test rcx, rcx\n"
            "jle 1f\n"
            "mov qword ptr [rsp], rdi\n"
            "mov rax, rdx\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8], rcx\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp], rdi\n"
            "2:\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* g, h pushed; then on one path g or h overwritten by an indexed store. */
T1_NOINLINE T1 int64_t sj_push_alias(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "test rcx, rcx\n"
            "jle 1f\n"
            "mov rax, rdx\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8], rcx\n"
            "1:\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* g, h pushed; then g or h overwritten by an indexed store (straight line). */
T1_NOINLINE T1 int64_t ss_push_idx(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "mov rax, rdx\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8], rcx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
#endif
