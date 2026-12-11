/* Fixture: joins with aliasing stores, registers changed after the
 * slot store, slot reloads through other bases, callee writes in loops, more 128-bit
 * pack forms, and SysV push forms. Win64 kk6/kw and SysV kk8/kw8 as in argslots.c. */
#include "t1corpus.h"

#if defined(_WIN32)
T1_NOINLINE T1 int64_t kk6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
T1_NOINLINE T1 int64_t kw(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 0x28]\n"
            "add rax, rcx\n"
            "add rax, qword ptr [rsp + 0x30]\n"
            "mov qword ptr [rsp + 0x28], 77\n"
            "ret\n"
            ".att_syntax");
}
/* Both paths store a to slot 5; one path then overwrites slot 5 or 6 by an indexed store. */
T1_NOINLINE T1 int64_t j_alias(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "test r9, r9\n"
            "jle 1f\n"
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
/* Slots stored in the entry block; one path writes slot 5 through a pointer; join; call. */
T1_NOINLINE T1 int64_t j_alias_pred(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "lea r10, [rsp + 0x20]\n"
            "test r9, r9\n"
            "jle 1f\n"
            "mov qword ptr [r10], r8\n"
            "1:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Both paths store r10 = 2a to slot 5; one path changes r10 after the store. */
T1_NOINLINE T1 int64_t j_reg_after(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "lea r10, [rcx + rcx]\n"
            "test r9, r9\n"
            "jle 1f\n"
            "mov qword ptr [rsp + 0x20], r10\n"
            "add r10, 1\n"
            "mov qword ptr [rsp + 0x28], r10\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], r10\n"
            "2:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Slot 5 = r10, then r10 changed in the same block before the call. */
T1_NOINLINE T1 int64_t j_same_block(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "lea r10, [rcx + rcx]\n"
            "mov qword ptr [rsp + 0x20], r10\n"
            "add r10, r9\n"
            "mov qword ptr [rsp + 0x28], r10\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Slot 5 = rbx stored in the loop, rbx changed after the store and before the call. */
T1_NOINLINE T1 int64_t j_loop_inner(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "sub rsp, 0x38\n"
            "mov esi, 3\n"
            "mov rbx, rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], rbx\n"
            "add rbx, 5\n"
            "mov rcx, rsi\n"
            "mov rdx, rbx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk6\n"
            "add rbx, rax\n"
            "dec rsi\n"
            "jne 1b\n"
            "mov rax, rbx\n"
            "add rsp, 0x38\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* kw writes slot 5; the caller reloads it through rbp. */
T1_NOINLINE T1 int64_t r_rbp_load(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbp\n"
            "mov rbp, rsp\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call kw\n"
            "add rax, qword ptr [rbp - 0x20]\n"
            "add rsp, 0x40\n"
            "pop rbp\n"
            "ret\n"
            ".att_syntax");
}
/* The address of slot 5 kept in rbx; kw writes the slot; the caller reads through rbx. */
T1_NOINLINE T1 int64_t r_saved_ptr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "lea rbx, [rsp + 0x20]\n"
            "call kw\n"
            "add rax, qword ptr [rbx]\n"
            "add rsp, 0x40\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* The slot is read through rbp before the call (k6 does not write it). */
T1_NOINLINE T1 int64_t r_rbp_before(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbp\n"
            "mov rbp, rsp\n"
            "push rbx\n"
            "sub rsp, 0x38\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "mov rbx, qword ptr [rbp - 0x20]\n"
            "imul rbx, rbx, 3\n"
            "call kk6\n"
            "add rax, rbx\n"
            "add rsp, 0x38\n"
            "pop rbx\n"
            "pop rbp\n"
            "ret\n"
            ".att_syntax");
}
/* Slot 5 stored as a, then rewritten through rbp before the call: e = c. */
T1_NOINLINE T1 int64_t r_rbp_store(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbp\n"
            "mov rbp, rsp\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "mov qword ptr [rbp - 0x20], r8\n"
            "call kk6\n"
            "add rsp, 0x40\n"
            "pop rbp\n"
            "ret\n"
            ".att_syntax");
}
/* kw in a loop with slots stored once: later iterations see 77. */
T1_NOINLINE T1 int64_t r_loop_kw(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "sub rsp, 0x38\n"
            "mov esi, 3\n"
            "xor ebx, ebx\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "1:\n"
            "mov rcx, rsi\n"
            "call kw\n"
            "add rbx, rax\n"
            "dec rsi\n"
            "jne 1b\n"
            "mov rax, rbx\n"
            "add rsp, 0x38\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* pinsrq pack: e = a, f = b. */
T1_NOINLINE T1 int64_t x_pinsrq(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "pinsrq xmm4, rdx, 1\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* movlhps pack: e = b, f = a. */
T1_NOINLINE T1 int64_t x_movlhps(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rdx\n"
            "movq xmm5, rcx\n"
            "movlhps xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* unpcklpd pack: e = a, f = c. */
T1_NOINLINE T1 int64_t x_unpcklpd(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, r8\n"
            "unpcklpd xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* shufpd: e = b (high of a:b), f = c (low of c:d). */
T1_NOINLINE T1 int64_t x_shufpd(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movq xmm6, r8\n"
            "movq xmm7, r9\n"
            "punpcklqdq xmm6, xmm7\n"
            "shufpd xmm4, xmm6, 1\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* punpckhqdq: e = b, f = d. */
T1_NOINLINE T1 int64_t x_unpckhqdq(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movq xmm6, r8\n"
            "movq xmm7, r9\n"
            "punpcklqdq xmm6, xmm7\n"
            "punpckhqdq xmm4, xmm6\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* 64-bit store from xmm: e = c, f = a. */
T1_NOINLINE T1 int64_t x_movq(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, r8\n"
            "movq qword ptr [rsp + 0x20], xmm4\n"
            "mov qword ptr [rsp + 0x28], rcx\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* 256-bit store: e = a, f = b (and two more slots). */
T1_NOINLINE T1 int64_t x_ymm(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "pinsrq xmm4, rdx, 1\n"
            "vinsertf128 ymm4, ymm4, xmm4, 1\n"
            "vmovups ymmword ptr [rsp + 0x20], ymm4\n"
            "vzeroupper\n"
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
T1_NOINLINE T1 int64_t kw8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 8]\n"
            "add rax, rdi\n"
            "add rax, qword ptr [rsp + 0x10]\n"
            "mov qword ptr [rsp + 8], 77\n"
            "ret\n"
            ".att_syntax");
}
/* push form, then the pushed g overwritten by a store: g = c, h = b. */
T1_NOINLINE T1 int64_t p_over(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "mov qword ptr [rsp], rdx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* push form, then h overwritten through a pointer: g = a, h = d. */
T1_NOINLINE T1 int64_t p_lea(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "lea rax, [rsp]\n"
            "mov qword ptr [rax + 8], rcx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* push for h, sub and store for g: g = a, h = b. */
T1_NOINLINE T1 int64_t p_mixed(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "sub rsp, 8\n"
            "mov qword ptr [rsp], rdi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* h pushed on two paths with different values; g pushed after the join. */
T1_NOINLINE T1 int64_t p_branch(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "test rdi, rdi\n"
            "jle 1f\n"
            "push rsi\n"
            "jmp 2f\n"
            "1:\n"
            "push rdx\n"
            "2:\n"
            "push rdi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* h pushed on two paths with the same value (b); g pushed after the join. */
T1_NOINLINE T1 int64_t p_branch_same(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "test rdi, rdi\n"
            "jle 1f\n"
            "push rsi\n"
            "jmp 2f\n"
            "1:\n"
            "push rsi\n"
            "2:\n"
            "push rdi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* push of immediates and memory: g = 7, h = the caller's own 7th (absent: whatever is there). */
T1_NOINLINE T1 int64_t p_imm(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push 9\n"
            "push 7\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* Two calls each with pushed slots; the second pushes pop and push again: g = a, h = b, then g = b, h = a. */
T1_NOINLINE T1 int64_t p_twice(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "mov rbx, rax\n"
            "pop rsi\n"
            "pop rdi\n"
            "push rsi\n"
            "push rdi\n"
            "mov edx, 3\n"
            "mov ecx, 4\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rsp, 16\n"
            "add rax, rbx\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* kw8 writes g; the caller pops g into rbx-saved value and returns it plus the result. */
T1_NOINLINE T1 int64_t p_pop_after_kw(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "call kw8\n"
            "pop rbx\n"
            "add rax, rbx\n"
            "pop rbx\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* The pushed g read through rsp before the call: g = a; result + 3a. */
T1_NOINLINE T1 int64_t p_rsp_load(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "mov rbx, qword ptr [rsp]\n"
            "imul rbx, rbx, 3\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "add rax, rbx\n"
            "add rsp, 16\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
#endif
