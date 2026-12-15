/* Float results of calls the text does not know, handed on: into a later
 * call's float argument (kept over another call in a preserved XMM
 * register, or spilled to the stack) and as the function's own result
 * (a running minimum, a call's result adjusted on one path). The MSVC
 * bodies are written as naked functions: each is what cl /O2 emits for the
 * C in the comment above it; the System V build runs the C. */
#include "t1corpus.h"

T1_NOINLINE T1 float fc_getf(int64_t a) { return (float)(a & 0xffff) * 0.25f + 1.0f; }
T1_NOINLINE T1 int64_t fc_getp(int64_t a) { return a * 3 + 1; }
T1_NOINLINE T1 int64_t fc_take(int64_t p, float f, int64_t c, int64_t d) {
    return p * 7 + (int64_t)(f * 8.0f) + c * 5 + d;
}
T1_NOINLINE T1 int64_t fc_take3(int64_t p, float f, float g, int64_t d) {
    return p * 7 + (int64_t)(f * 8.0f) + (int64_t)(g * 16.0f) + d;
}
T1_NOINLINE T1 int64_t fc_step(int64_t a) { return a & 1; }
T1_NOINLINE T1 float fc_rem(float a, float b) { return a - b * (float)(int32_t)(a / b); }

float (*volatile fc_pgetf)(int64_t) = fc_getf;
int64_t (*volatile fc_pgetp)(int64_t) = fc_getp;
int64_t (*volatile fc_ptake)(int64_t, float, int64_t, int64_t) = fc_take;
int64_t (*volatile fc_ptake3)(int64_t, float, float, int64_t) = fc_take3;
int64_t (*volatile fc_pstep)(int64_t) = fc_step;
float (*volatile fc_prem)(float, float) = fc_rem;

/* A float result kept over a call in a preserved register, then passed in
   the second position. */
T1 int64_t fc_kept(int64_t a, int64_t b, int64_t c, int64_t d) {
    float f = fc_pgetf(a + 1);
    int64_t p = fc_pgetp(b);
    return fc_ptake(p, f, c, d);
}
/* Two float results passed in the second and third positions. */
T1 int64_t fc_two(int64_t a, int64_t b, int64_t d) {
    float f = fc_pgetf(a + 1);
    float g = fc_pgetf(b);
    int64_t p = fc_pgetp(d);
    return fc_ptake3(p, f, g, d);
}
/* A float result plus a constant, passed in the second position. */
T1 int64_t fc_sum(int64_t a, int64_t b, int64_t c) {
    float f = fc_pgetf(a + 1) + 2.0f;
    return fc_ptake(fc_pgetp(b), f, c, a);
}
/* A running minimum of call results, or a constant on the early exit. */
T1 float fc_min(float *p, int64_t k) {
    if (*p > 100.0f) return 1.0f;
    float m = 1.0f;
    if (fc_pstep(k)) {
        float v = fc_pgetf(k);
        m = v < m ? v : m;
    }
    fc_pstep(k + 1);
    return m;
}
/* A call's float result, wrapped into (-180, 180] on one path. */
T1 float fc_wrap(float a, float b) {
    float r = fc_prem(a - b, 360.0f);
    if (a > b) {
        if (r >= 180.0f) r -= 360.0f;
    } else if (r <= -180.0f) {
        r += 360.0f;
    }
    return r;
}

#if defined(_WIN32)
__attribute__((used)) static const float fm_k360 = 360.0f;
__attribute__((used)) static const float fm_km360 = -360.0f;
__attribute__((used)) static const float fm_k180 = 180.0f;
__attribute__((used)) static const float fm_km180 = -180.0f;
__attribute__((used)) static const float fm_k1 = 1.0f;
__attribute__((used)) static const float fm_k100 = 100.0f;
__attribute__((used)) static const double fm_k3d = 3.0;
__attribute__((used)) static const float fm_k3f = 3.0f;
__attribute__((used)) static uint64_t fm_cookie = 0x2b992ddfa232;
__attribute__((noinline)) void fm_report(void) { __builtin_trap(); }
/* The body of the Microsoft x64 runtime's stack-cookie check. */
__attribute__((naked, noinline)) void fm_check(void) {
    __asm__(".intel_syntax noprefix\n"
            "cmp rcx, [rip + fm_cookie]\n"
            "jne 2f\n"
            "rol rcx, 0x10\n"
            "test cx, 0xffff\n"
            "jne 1f\n"
            "ret\n"
            "1: ror rcx, 0x10\n"
            "2: jmp fm_report\n"
            ".att_syntax\n");
}
/* The load configuration directory: IMAGE_LOAD_CONFIG_DIRECTORY64 up to
   its SecurityCookie field (offset 88), which names `fm_cookie`. */
struct fm_load_config {
    unsigned int size;
    unsigned char before[84];
    uint64_t *security_cookie;
    unsigned char after[16];
};
__attribute__((used)) const struct fm_load_config _load_config_used = {
    sizeof(struct fm_load_config), {0}, &fm_cookie, {0}};
#undef T1_NOINLINE
#define T1_NOINLINE __attribute__((naked))
/* int64_t fm_kept(int64_t a, int64_t b, int64_t c, int64_t d) {
       float f = fc_pgetf(a + 1); int64_t p = fc_pgetp(b); return fc_ptake(p, f, c, d); } */
T1_NOINLINE T1 int64_t fm_kept(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "sub rsp, 0x30\n"
            "movaps xmmword ptr [rsp + 0x20], xmm6\n"
            "mov rsi, r8\n"
            "mov rdi, r9\n"
            "mov rbx, rdx\n"
            "inc rcx\n"
            "call qword ptr [rip + fc_pgetf]\n"
            "movaps xmm6, xmm0\n"
            "mov rcx, rbx\n"
            "call qword ptr [rip + fc_pgetp]\n"
            "mov r9, rdi\n"
            "mov r8, rsi\n"
            "movaps xmm1, xmm6\n"
            "mov rcx, rax\n"
            "call qword ptr [rip + fc_ptake]\n"
            "movaps xmm6, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x30\n"
            "pop rdi\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* The same with the float spilled to the stack over the second call. */
T1_NOINLINE T1 int64_t fm_spill(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "sub rsp, 0x30\n"
            "mov rsi, r8\n"
            "mov rdi, r9\n"
            "mov rbx, rdx\n"
            "inc rcx\n"
            "call qword ptr [rip + fc_pgetf]\n"
            "movss dword ptr [rsp + 0x2c], xmm0\n"
            "mov rcx, rbx\n"
            "call qword ptr [rip + fc_pgetp]\n"
            "mov r9, rdi\n"
            "mov r8, rsi\n"
            "movss xmm1, dword ptr [rsp + 0x2c]\n"
            "mov rcx, rax\n"
            "call qword ptr [rip + fc_ptake]\n"
            "add rsp, 0x30\n"
            "pop rdi\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* float fm_min(float *p, int64_t k) {
       if (*p > 100.0f) return 1.0f; float m = 1.0f;
       if (fc_pstep(k)) { float v = p[1]; m = v < m ? v : m; }
       fc_pstep(k + 1); return m; } */
T1_NOINLINE T1 float fm_min(float *p, int64_t k) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "sub rsp, 0x38\n"
            "movaps xmmword ptr [rsp + 0x20], xmm7\n"
            "mov rsi, rcx\n"
            "mov rbx, rdx\n"
            "movss xmm0, dword ptr [rcx]\n"
            "comiss xmm0, dword ptr [rip + fm_k100]\n"
            "jbe 1f\n"
            "movss xmm0, dword ptr [rip + fm_k1]\n"
            "jmp 3f\n"
            "1:\n"
            "movss xmm7, dword ptr [rip + fm_k1]\n"
            "mov rcx, rdx\n"
            "call qword ptr [rip + fc_pstep]\n"
            "test al, al\n"
            "je 2f\n"
            "movss xmm1, dword ptr [rsi + 4]\n"
            "minss xmm1, xmm7\n"
            "movaps xmm7, xmm1\n"
            "2:\n"
            "lea rcx, [rbx + 1]\n"
            "call qword ptr [rip + fc_pstep]\n"
            "movaps xmm0, xmm7\n"
            "3:\n"
            "movaps xmm7, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x38\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* float fm_wrap(float a, float b) {
       float r = fc_rem(a - b, 360.0f);
       if (a > b) { if (r >= 180.0f) r -= 360.0f; } else if (r <= -180.0f) r += 360.0f;
       return r; } */
T1_NOINLINE T1 float fm_wrap(float a, float b) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movaps xmmword ptr [rsp + 0x30], xmm6\n"
            "movaps xmm6, xmm0\n"
            "movaps xmmword ptr [rsp + 0x20], xmm7\n"
            "movaps xmm7, xmm1\n"
            "movss xmm1, dword ptr [rip + fm_k360]\n"
            "subss xmm0, xmm7\n"
            "call fc_rem\n"
            "comiss xmm6, xmm7\n"
            "jbe 1f\n"
            "comiss xmm0, dword ptr [rip + fm_k180]\n"
            "jb 2f\n"
            "addss xmm0, dword ptr [rip + fm_km360]\n"
            "movaps xmm6, xmmword ptr [rsp + 0x30]\n"
            "movaps xmm7, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "ret\n"
            "1:\n"
            "comiss xmm0, dword ptr [rip + fm_km180]\n"
            "ja 2f\n"
            "addss xmm0, dword ptr [rip + fm_k360]\n"
            "2:\n"
            "movaps xmm6, xmmword ptr [rsp + 0x30]\n"
            "movaps xmm7, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* The same through a pointer the text does not know. */
T1_NOINLINE T1 float fm_wrapi(float a, float b) {
    __asm__(".intel_syntax noprefix\n"
            "sub rsp, 0x48\n"
            "movaps xmmword ptr [rsp + 0x30], xmm6\n"
            "movaps xmm6, xmm0\n"
            "movaps xmmword ptr [rsp + 0x20], xmm7\n"
            "movaps xmm7, xmm1\n"
            "movss xmm1, dword ptr [rip + fm_k360]\n"
            "subss xmm0, xmm7\n"
            "call qword ptr [rip + fc_prem]\n"
            "comiss xmm6, xmm7\n"
            "jbe 1f\n"
            "comiss xmm0, dword ptr [rip + fm_k180]\n"
            "jb 2f\n"
            "addss xmm0, dword ptr [rip + fm_km360]\n"
            "movaps xmm6, xmmword ptr [rsp + 0x30]\n"
            "movaps xmm7, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "ret\n"
            "1:\n"
            "comiss xmm0, dword ptr [rip + fm_km180]\n"
            "ja 2f\n"
            "addss xmm0, dword ptr [rip + fm_k360]\n"
            "2:\n"
            "movaps xmm6, xmmword ptr [rsp + 0x30]\n"
            "movaps xmm7, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "ret\n"
            ".att_syntax");
}
/* fm_kept with the callee loaded into RDX first, as a call through a
   table entry does. */
T1_NOINLINE T1 int64_t fm_kept_rdx(int64_t a, int64_t b, int64_t c, int64_t d) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "push rdi\n"
            "sub rsp, 0x30\n"
            "vmovaps xmmword ptr [rsp + 0x20], xmm6\n"
            "mov rsi, r8\n"
            "mov rdi, r9\n"
            "mov rbx, rdx\n"
            "inc rcx\n"
            "call qword ptr [rip + fc_pgetf]\n"
            "vmovaps xmm6, xmm0\n"
            "mov rcx, rbx\n"
            "call qword ptr [rip + fc_pgetp]\n"
            "mov rdx, qword ptr [rip + fc_ptake]\n"
            "mov r9, rdi\n"
            "mov r8, rsi\n"
            "vmovaps xmm1, xmm6\n"
            "mov rcx, rax\n"
            "call rdx\n"
            "vmovaps xmm6, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x30\n"
            "pop rdi\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* fm_min with a stack cookie, checked by the runtime's check after the
   result is in XMM0: RAX holds the cookie on the early exit and a call's
   RAX on the other. */
T1_NOINLINE T1 float fm_minc(float *p, int64_t k) {
    __asm__(".intel_syntax noprefix\n"
            "push rbx\n"
            "push rsi\n"
            "sub rsp, 0x48\n"
            "movaps xmmword ptr [rsp + 0x20], xmm7\n"
            "mov rax, qword ptr [rip + fm_cookie]\n"
            "xor rax, rsp\n"
            "mov qword ptr [rsp + 0x38], rax\n"
            "mov rsi, rcx\n"
            "mov rbx, rdx\n"
            "movss xmm0, dword ptr [rcx]\n"
            "comiss xmm0, dword ptr [rip + fm_k100]\n"
            "jbe 1f\n"
            "movss xmm0, dword ptr [rip + fm_k1]\n"
            "jmp 3f\n"
            "1:\n"
            "movss xmm7, dword ptr [rip + fm_k1]\n"
            "mov rcx, rdx\n"
            "call qword ptr [rip + fc_pstep]\n"
            "test al, al\n"
            "je 2f\n"
            "movss xmm1, dword ptr [rsi + 4]\n"
            "minss xmm1, xmm7\n"
            "movaps xmm7, xmm1\n"
            "2:\n"
            "lea rcx, [rbx + 1]\n"
            "call qword ptr [rip + fc_pstep]\n"
            "movaps xmm0, xmm7\n"
            "3:\n"
            "mov rcx, qword ptr [rsp + 0x38]\n"
            "xor rcx, rsp\n"
            "call fm_check\n"
            "movaps xmm7, xmmword ptr [rsp + 0x20]\n"
            "add rsp, 0x48\n"
            "pop rsi\n"
            "pop rbx\n"
            "ret\n"
            ".att_syntax");
}
/* What MSVC emits for `__m128d __vectorcall fm_vscale(__m128d a) { return
   _mm_mul_sd(a, _mm_set_sd(3.0)); }`, which is also its code for `double
   f(double a) { return a * 3.0; }`: the result's upper lane is the
   argument's. */
T1_NOINLINE T1 double fm_vscale(double a) {
    __asm__(".intel_syntax noprefix\n"
            "mulsd xmm0, qword ptr [rip + fm_k3d]\n"
            "ret\n"
            ".att_syntax");
}
/* `__m128 __vectorcall fm_vscalef(__m128 a) { return _mm_mul_ss(a,
   _mm_set_ss(3.0f)); }` */
T1_NOINLINE T1 float fm_vscalef(float a) {
    __asm__(".intel_syntax noprefix\n"
            "mulss xmm0, dword ptr [rip + fm_k3f]\n"
            "ret\n"
            ".att_syntax");
}
/* `__m128d __vectorcall fm_vadd(__m128d a, __m128d b) { return
   _mm_add_sd(a, b); }` */
T1_NOINLINE T1 double fm_vadd(double a, double b) {
    __asm__(".intel_syntax noprefix\n"
            "addsd xmm0, xmm1\n"
            "ret\n"
            ".att_syntax");
}
#endif
