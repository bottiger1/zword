/* Fixture: stack arguments of calls, stored in every form a caller may use.
 * Win64: callers of kk6(a..f) = a + 3b + 5c + 7d + 11e + 13f (e, f at [rsp+0x20/0x28]).
 * SysV: callers of k8(a..h) = a + 3b + 5c + 7d + 11e + 13f + 17g + 19h (g, h at [rsp], [rsp+8]).
 * Naked bodies so the shapes are exact. */
#include "t1corpus.h"

#if defined(_WIN32)
T1_NOINLINE T1 int64_t kk6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Slot 5 = a, slot 6 = b, then slot 5 or 6 overwritten with d through an indexed address (c & 1). */
T1_NOINLINE T1 int64_t w_alias_idx(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "mov rax, r8\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8 + 0x20], r9\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Slot 5 = a, then overwritten with d through a pointer register on one path. */
T1_NOINLINE T1 int64_t w_alias_ptr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "lea rax, [rsp + 0x20]\n"
            "test r8b, 1\n"
            "je 1f\n"
            "mov qword ptr [rax], r9\n"
            "1:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Slot 5 = b on one path, c on the other. */
T1_NOINLINE T1 int64_t w_paths(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], r9\n"
            "test rcx, rcx\n"
            "jle 1f\n"
            "mov qword ptr [rsp + 0x20], rdx\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], r8\n"
            "2:\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Slot 5 = a on one path; on the other the same register is stored but after it changed. */
T1_NOINLINE T1 int64_t w_paths_reg(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], r9\n"
            "test rdx, rdx\n"
            "jle 1f\n"
            "add rcx, 5\n"
            "1:\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* A call in a loop; slot 5 = a before the loop and the running sum after each call (back edge). */
T1_NOINLINE T1 int64_t w_loop_back(int64_t a, int64_t b, int64_t c, int64_t d) {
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
            "mov rdx, rbx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk6\n"
            "add rbx, rax\n"
            "mov qword ptr [rsp + 0x20], rbx\n"
            "dec rsi\n"
            "jne 1b\n"
            "mov rax, rbx\n"
            "add rsp, 0x38\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* A call in a loop; slots stored once before the loop, nothing stores them in it. */
T1_NOINLINE T1 int64_t w_loop_inv(int64_t a, int64_t b, int64_t c, int64_t d) {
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
/* A callee that writes its own fifth argument slot. */
T1_NOINLINE T1 int64_t kw(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 0x28]\n"
            "add rax, rcx\n"
            "add rax, qword ptr [rsp + 0x30]\n"
            "mov qword ptr [rsp + 0x28], 77\n"
            "ret\n"
            ".att_syntax");
}
/* The caller reloads slot 5 after kw wrote it. */
T1_NOINLINE T1 int64_t w_reload(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call kw\n"
            "add rax, qword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* kw called twice; the second call reuses slot 5, which kw changed. */
T1_NOINLINE T1 int64_t w_reuse(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call kw\n"
            "mov rbx, rax\n"
            "mov ecx, 1\n"
            "call kw\n"
            "add rax, rbx\n"
            "add rsp, 0x40\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* kk6 called twice; the second call reuses both slots unchanged. */
T1_NOINLINE T1 int64_t w_reuse6(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call kk6\n"
            "mov rbx, rax\n"
            "mov ecx, 1\n"
            "mov edx, 2\n"
            "mov r8d, 3\n"
            "mov r9d, 4\n"
            "call kk6\n"
            "add rax, rbx\n"
            "add rsp, 0x40\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* The slot is read before the call through an indexed address (slot 5 or 6 by c & 1). */
T1_NOINLINE T1 int64_t w_load_idx(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "and r8, 1\n"
            "mov rbx, qword ptr [rsp + r8*8 + 0x20]\n"
            "call kk6\n"
            "add rax, rbx\n"
            "add rsp, 0x40\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* A callee that reads *a and then its own fifth slot. */
T1_NOINLINE T1 int64_t kp(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov qword ptr [rcx], 9\n"
            "mov rax, qword ptr [rsp + 0x28]\n"
            "add rax, qword ptr [rsp + 0x30]\n"
            "ret\n"
            ".att_syntax");
}
/* The address of slot 5 is the first argument: kp writes the slot through it. */
T1_NOINLINE T1 int64_t w_addr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rdx\n"
            "mov qword ptr [rsp + 0x28], r8\n"
            "lea rcx, [rsp + 0x20]\n"
            "call kp\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* One 128-bit store with the halves swapped: slot 5 = b, slot 6 = a. */
T1_NOINLINE T1 int64_t w_x_swap(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rdx\n"
            "movq xmm5, rcx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* pshufd swaps the halves after the pack: slot 5 = b, slot 6 = a. */
T1_NOINLINE T1 int64_t w_x_shuf(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "pshufd xmm4, xmm4, 0x4e\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* A 128-bit store over the r9 home slot and slot 5: slot 5 = b (high half). Slot 6 = c. */
T1_NOINLINE T1 int64_t w_x_straddle(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], r8\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x18], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* A 128-bit store, then slot 6 overwritten by a 64-bit store: slot 5 = a, slot 6 = d. */
T1_NOINLINE T1 int64_t w_x_over(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "mov qword ptr [rsp + 0x28], r9\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* A 64-bit store, then a 128-bit store over it: slot 5 = a, slot 6 = b. */
T1_NOINLINE T1 int64_t w_x_under(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x28], r9\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* movlps/movhps halves: slot 5 = low of xmm4 (a), slot 6 = c via movhps of a second register. */
T1_NOINLINE T1 int64_t w_x_lohi(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm4, rcx\n"
            "movq xmm5, rdx\n"
            "movq xmm0, r8\n"
            "punpcklqdq xmm5, xmm0\n"
            "movlps qword ptr [rsp + 0x20], xmm4\n"
            "movhps qword ptr [rsp + 0x28], xmm5\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Hand-on: the caller's own e, f copied by one 128-bit load and store, after writing its own e. */
T1_NOINLINE T1 int64_t w_hand_mod(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x70], rcx\n"
            "movups xmm4, xmmword ptr [rsp + 0x70]\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Hand-on with the halves swapped: kk6(a, b, c, d, f, e). */
T1_NOINLINE T1 int64_t w_hand_swap(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movups xmm4, xmmword ptr [rsp + 0x70]\n"
            "pshufd xmm4, xmm4, 0x4e\n"
            "movups xmmword ptr [rsp + 0x20], xmm4\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Hand-on shifted by one slot: kk6(a, b, c, d, f, x) where x is the caller's 7th (absent: [rsp+0x80]). */
T1_NOINLINE T1 int64_t w_hand_shift(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov rax, qword ptr [rsp + 0x78]\n"
            "mov qword ptr [rsp + 0x20], rax\n"
            "mov qword ptr [rsp + 0x28], rcx\n"
            "call kk6\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Hand-on through 64-bit loads, then the caller's own slot changed before the call. */
T1_NOINLINE T1 int64_t w_hand_late(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov rax, qword ptr [rsp + 0x70]\n"
            "mov qword ptr [rsp + 0x20], rax\n"
            "mov qword ptr [rsp + 0x70], rdx\n"
            "mov rax, qword ptr [rsp + 0x78]\n"
            "mov qword ptr [rsp + 0x28], rax\n"
            "add qword ptr [rsp + 0x28], 1\n"
            "call kk6\n"
            "add rax, qword ptr [rsp + 0x70]\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
#else
T1_NOINLINE T1 int64_t k8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * g + 19 * h;
}
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* push form: k8(a, b, c, d, 1, 2, a, b); popped afterwards into dead registers. */
T1_NOINLINE T1 int64_t s_push(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "pop rcx\n"
            "pop rdx\n"
            "add rsp, 8\n"
            "ret\n"
            ".att_syntax");
}
/* A callee that writes its seventh argument slot. */
T1_NOINLINE T1 int64_t kw8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rsp + 8]\n"
            "add rax, rdi\n"
            "add rax, qword ptr [rsp + 0x10]\n"
            "mov qword ptr [rsp + 8], 77\n"
            "ret\n"
            ".att_syntax");
}
/* push form; the popped slot (written by kw8) is used. */
T1_NOINLINE T1 int64_t s_push_pop(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "call kw8\n"
            "pop rcx\n"
            "add rax, rcx\n"
            "pop rdx\n"
            "add rsp, 8\n"
            "ret\n"
            ".att_syntax");
}
/* push form; the popped register feeds the next call (a hand-on of the slot value). */
T1_NOINLINE T1 int64_t s_pop_next(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "call kw8\n"
            "mov rbx, rax\n"
            "pop rdi\n"
            "pop rsi\n"
            "push rsi\n"
            "push rdi\n"
            "mov edx, 3\n"
            "mov ecx, 4\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "add rsp, 16\n"
            "add rax, rbx\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* mov form; slot g = b on one path, c on the other. */
T1_NOINLINE T1 int64_t s_paths(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "mov qword ptr [rsp + 8], rcx\n"
            "test rdi, rdi\n"
            "jle 1f\n"
            "mov qword ptr [rsp], rsi\n"
            "jmp 2f\n"
            "1:\n"
            "mov qword ptr [rsp], rdx\n"
            "2:\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* mov form; slot g aliased through an indexed store (c & 1 selects g or h). */
T1_NOINLINE T1 int64_t s_alias_idx(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "mov qword ptr [rsp], rdi\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "mov rax, rdx\n"
            "and rax, 1\n"
            "mov qword ptr [rsp + rax*8], rcx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* A call in a loop; slot g = a first, then the running sum stored after the call. */
T1_NOINLINE T1 int64_t s_loop_back(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push r12\n"
            "sub rsp, 0x18\n"
            "mov r12d, 3\n"
            "xor ebx, ebx\n"
            "mov qword ptr [rsp], rdi\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "1:\n"
            "mov rdi, r12\n"
            "mov rsi, rbx\n"
            "mov edx, 1\n"
            "mov ecx, 2\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "add rbx, rax\n"
            "mov qword ptr [rsp], rbx\n"
            "dec r12\n"
            "jne 1b\n"
            "mov rax, rbx\n"
            "add rsp, 0x18\n"
            "pop r12\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* mov form, kw8 writes slot g; the caller reloads it. */
T1_NOINLINE T1 int64_t s_reload(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "mov qword ptr [rsp], rdi\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "call kw8\n"
            "add rax, qword ptr [rsp]\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* mov form, kw8 called twice with the same slots. */
T1_NOINLINE T1 int64_t s_reuse(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x10\n"
            "mov qword ptr [rsp], rdi\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "call kw8\n"
            "mov rbx, rax\n"
            "mov edi, 1\n"
            "call kw8\n"
            "add rax, rbx\n"
            "add rsp, 0x10\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* 128-bit store with swapped halves: g = b, h = a. */
T1_NOINLINE T1 int64_t s_x_swap(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "movq xmm4, rsi\n"
            "movq xmm5, rdi\n"
            "punpcklqdq xmm4, xmm5\n"
            "movups xmmword ptr [rsp], xmm4\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* Hand-on: the caller's own 7th/8th (its g, h) passed on swapped through pushes. */
T1_NOINLINE T1 int64_t s_hand(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push qword ptr [rsp + 0x10]\n"
            "push qword ptr [rsp + 0x20]\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call k8\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
#endif
