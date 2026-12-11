/* Fixture: callers of forwarders that jump to targets they do not know,
 * XMM0 left over a call, and indirect calls handing on floats. */
#include "t1corpus.h"

T1_NOINLINE T1 double kd(double a, int64_t b) {
    return a * 2.0 + (double)b;
}
T1_NOINLINE T1 double kd2(int64_t b, double a) {
    return a * 3.0 - (double)b;
}
double (*volatile gpd)(double, int64_t) = kd;
double (*volatile gpd2)(int64_t, double) = kd2;
/* Indirect calls handing on a float the function received, untouched. */
T1 double i_d(double a, int64_t b) {
    return gpd(a, b + 1);
}
T1 double i_d2(int64_t b, double a) {
    return gpd2(b + 1, a);
}
T1 double i_dn(double a, int64_t b) {
    double r = gpd(a, b + 1);
    return r + 1.0;
}

#if defined(_WIN32)
T1_NOINLINE T1 int64_t kk6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
T1_NOINLINE T1 int64_t kv6(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    return 3 * b + 5 * c + 7 * d + 11 * e + 13 * f;
}
T1_NOINLINE T1 int64_t kk7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * g;
}
int64_t (*volatile gp)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = kk6;
int64_t (*volatile gp7)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = kk7;
void *vt[2] = { 0, (void *)kv6 };
struct { void **vt; } obj = { vt };
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Tail jump through a data pointer. */
T1_NOINLINE T1 int64_t fw(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "jmp qword ptr [rip + gp]\n"
            ".att_syntax");
}
/* Tail jump through a data pointer to a 7-argument function. */
T1_NOINLINE T1 int64_t fw7(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "jmp qword ptr [rip + gp7]\n"
            ".att_syntax");
}
/* Virtual forwarder: jump through the second vtable slot of *a. */
T1_NOINLINE T1 int64_t fv(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rcx]\n"
            "jmp qword ptr [rax + 8]\n"
            ".att_syntax");
}
/* Forwarder through a register loaded from data. */
T1_NOINLINE T1 int64_t fr(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rip + gp]\n"
            "jmp rax\n"
            ".att_syntax");
}
/* Jumps through gp only when a != 0, else returns 0. */
T1_NOINLINE T1 int64_t fc(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "test rcx, rcx\n"
            "je 1f\n"
            "jmp qword ptr [rip + gp]\n"
            "1:\n"
            "xor eax, eax\n"
            "ret\n"
            ".att_syntax");
}
/* Chain: a direct tail jump to fw. */
T1_NOINLINE T1 int64_t fch(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "jmp fw\n"
            ".att_syntax");
}
/* Writes 5 into its fifth slot, then jumps through gp. */
T1_NOINLINE T1 int64_t fset(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f) {
    __asm__(".intel_syntax noprefix\n"
            "mov qword ptr [rsp + 0x28], 5\n"
            "jmp qword ptr [rip + gp]\n"
            ".att_syntax");
}
/* fv(&obj, b, c, d, a, b). */
T1_NOINLINE T1 int64_t c_fv(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "lea rcx, [rip + obj]\n"
            "call fv\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fr(a, b, c, d, b, c). */
T1_NOINLINE T1 int64_t c_fr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rdx\n"
            "mov qword ptr [rsp + 0x28], r8\n"
            "call fr\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fc(a, b, c, d, d, a). */
T1_NOINLINE T1 int64_t c_fc(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], r9\n"
            "mov qword ptr [rsp + 0x28], rcx\n"
            "call fc\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fch(a, b, c, d, c, b). */
T1_NOINLINE T1 int64_t c_fch(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], r8\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call fch\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fset(a, b, c, d, a, b): fset replaces e. */
T1_NOINLINE T1 int64_t c_fset(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call fset\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Only slot 6 stored for fw; slot 5 still holds the 0 stored for kk6. */
T1_NOINLINE T1 int64_t c_only6(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], 0\n"
            "mov qword ptr [rsp + 0x28], 0\n"
            "call kk6\n"
            "mov rcx, rax\n"
            "mov edx, 1\n"
            "mov r8d, 2\n"
            "mov r9d, 3\n"
            "mov qword ptr [rsp + 0x28], 4\n"
            "call fw\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Slots stored for kk6, then fw called with no new stores: kk6 again sees a, b. */
T1_NOINLINE T1 int64_t c_reuse(int64_t a, int64_t b, int64_t c, int64_t d) {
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
            "call fw\n"
            "add rax, rbx\n"
            "add rsp, 0x40\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* fw(a, b, c, d, a, b) and slot 5 reloaded after the call. */
T1_NOINLINE T1 int64_t c_reload(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call fw\n"
            "add rax, qword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fw7 with slots 5, 6, 7 = a, b, c. */
T1_NOINLINE T1 int64_t c_seven(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x58\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "mov qword ptr [rsp + 0x30], r8\n"
            "call fw7\n"
            "add rsp, 0x58\n"
            "ret\n"
            ".att_syntax");
}
/* fw with slots 5, 6 = a, b; slot 7 is a local the caller stores and reloads before the call. */
T1_NOINLINE T1 int64_t c_local7(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x40\n"
            "mov qword ptr [rsp + 0x30], r9\n"
            "mov rbx, qword ptr [rsp + 0x30]\n"
            "mov qword ptr [rsp + 0x20], rcx\n"
            "mov qword ptr [rsp + 0x28], rdx\n"
            "call fw\n"
            "add rax, rbx\n"
            "add rsp, 0x40\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* fw with slot 5 written by a 32-bit store of b and slot 6 = c (upper half of slot 5 zeroed first). */
T1_NOINLINE T1 int64_t c_w32(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], 0\n"
            "mov dword ptr [rsp + 0x20], edx\n"
            "mov qword ptr [rsp + 0x28], r8\n"
            "call fw\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fw with slot 5 written by a 32-bit store of b only: the upper half is the caller's -1. */
T1_NOINLINE T1 int64_t c_w32b(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "mov qword ptr [rsp + 0x20], -1\n"
            "mov qword ptr [rsp + 0x28], r8\n"
            "mov rax, rcx\n"
            "mov dword ptr [rsp + 0x20], edx\n"
            "call fw\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Keeps XMM0; returns 99 in RAX. */
T1_NOINLINE T1 int64_t kkeep(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "mov eax, 99\n"
            "ret\n"
            ".att_syntax");
}
/* Returns double: XMM0 = bits of a, used for slot 5, kept over kkeep. */
T1_NOINLINE T1 double p2_d(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm0, rcx\n"
            "movq qword ptr [rsp + 0x20], xmm0\n"
            "call kkeep\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Returns int: same body as p2_d; RAX = 99. */
T1_NOINLINE T1 int64_t p2_i(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm0, rcx\n"
            "movq qword ptr [rsp + 0x20], xmm0\n"
            "call kkeep\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Returns double: XMM0 = bits of a, not otherwise used, kept over kkeep. */
T1_NOINLINE T1 double p2_d_plain(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm0, rcx\n"
            "call kkeep\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* Returns double: XMM0 = a + a, kept over kkeep, a also stored to slot 5. */
T1_NOINLINE T1 double p2_d_add(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movq xmm0, rcx\n"
            "movq qword ptr [rsp + 0x20], xmm0\n"
            "addsd xmm0, xmm0\n"
            "call kkeep\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
#else
T1_NOINLINE T1 int64_t kk8(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    return a + 3 * b + 5 * c + 7 * d + 11 * e + 13 * f + 17 * g + 19 * h;
}
int64_t (*volatile gp8)(int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t, int64_t) = kk8;
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* Tail jump through a data pointer. */
T1_NOINLINE T1 int64_t sf(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "jmp qword ptr [rip + gp8]\n"
            ".att_syntax");
}
/* GOT-style: pointer loaded into a register, then jmp. */
T1_NOINLINE T1 int64_t sr(int64_t a, int64_t b, int64_t c, int64_t d, int64_t e, int64_t f, int64_t g, int64_t h) {
    __asm__(".intel_syntax noprefix\n"
            "mov rax, qword ptr [rip + gp8]\n"
            "jmp rax\n"
            ".att_syntax");
}
/* sf(a, b, c, d, 1, 2, a, b) by pushes. */
T1_NOINLINE T1 int64_t s_sf(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 8\n"
            "push rsi\n"
            "push rdi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call sf\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* sr(a, b, c, d, 1, 2, c, d) by movs. */
T1_NOINLINE T1 int64_t s_sr(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "mov qword ptr [rsp], rdx\n"
            "mov qword ptr [rsp + 8], rcx\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call sr\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* Slots stored for kk8, then sf with no new stores. */
T1_NOINLINE T1 int64_t s_reuse(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "sub rsp, 0x10\n"
            "mov qword ptr [rsp], rdi\n"
            "mov qword ptr [rsp + 8], rsi\n"
            "mov r8d, 1\n"
            "mov r9d, 2\n"
            "call kk8\n"
            "mov rbx, rax\n"
            "mov edi, 1\n"
            "mov esi, 2\n"
            "mov edx, 3\n"
            "mov ecx, 4\n"
            "mov r8d, 5\n"
            "mov r9d, 6\n"
            "call sf\n"
            "add rax, rbx\n"
            "add rsp, 0x10\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* Keeps XMM0; returns 99 in RAX. */
T1_NOINLINE T1 int64_t skeep(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "mov eax, 99\n"
            "ret\n"
            ".att_syntax");
}
/* Returns double: XMM0 = bits of a, used for g, kept over skeep. */
T1_NOINLINE T1 double sp2_d(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "movq xmm0, rdi\n"
            "movq qword ptr [rsp], xmm0\n"
            "call skeep\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
/* Returns int: same body as sp2_d. */
T1_NOINLINE T1 int64_t sp2_i(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x18\n"
            "movq xmm0, rdi\n"
            "movq qword ptr [rsp], xmm0\n"
            "call skeep\n"
            "add rsp, 0x18\n"
            "ret\n"
            ".att_syntax");
}
#endif
