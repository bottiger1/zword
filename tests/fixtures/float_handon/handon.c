/* Calls through a pointer that hand on a position the caller received,
 * for tests/onecall.rs. The callers are naked so that each body is
 * exactly the shape clang emits for the C in the comment above it. None
 * of the image is ever run. */
#include <stdint.h>

#define EXPORT __declspec(dllexport)
#define NAKED EXPORT __attribute__((naked))
#define ASM(body) __asm__(".intel_syntax noprefix\n" body ".att_syntax")

EXPORT float fh_ninety = 90.0f;
EXPORT void *fh_pointer;

/* `return fh_pointer(a, 90.0f);` for `float (*)(float, float)`: XMM0 and
 * RCX both still hold what the function received, so position 0 may pass
 * either. */
NAKED float fh_pass(float a) {
    ASM("sub rsp, 0x28\n"
        "mov rax, qword ptr [rip + fh_pointer]\n"
        "movss xmm1, dword ptr [rip + fh_ninety]\n"
        "call rax\n"
        "add rsp, 0x28\n"
        "ret\n");
}

/* `return fh_pointer(5, 90.0f);`: the function set RCX for the call. */
NAKED float fh_set(void) {
    ASM("sub rsp, 0x28\n"
        "mov rax, qword ptr [rip + fh_pointer]\n"
        "mov ecx, 5\n"
        "movss xmm1, dword ptr [rip + fh_ninety]\n"
        "call rax\n"
        "add rsp, 0x28\n"
        "ret\n");
}

EXPORT int32_t fh_count;
EXPORT int32_t fh_other;

/* An image function that reads RCX and writes no argument register: a
 * caller's RCX is left as it set it. */
NAKED void fh_helper(int32_t v) {
    ASM("add dword ptr [rip + fh_count], ecx\n"
        "ret\n");
}

/* `fh_helper(5); return fh_pointer(5);` as MSVC /O2 keeps it: RCX set for
 * the first call and left in place for the second. */
NAKED int64_t fh_kept(void) {
    ASM("sub rsp, 0x28\n"
        "mov ecx, 5\n"
        "call fh_helper\n"
        "mov rax, qword ptr [rip + fh_pointer]\n"
        "call rax\n"
        "add rsp, 0x28\n"
        "ret\n");
}

/* `return fh_pointer(c ? a : fh_other * 3);`: RCX the entry value on one
 * path, computed on the other. */
NAKED int64_t fh_join(int64_t a, int32_t c) {
    ASM("sub rsp, 0x28\n"
        "test edx, edx\n"
        "jne 1f\n"
        "mov eax, dword ptr [rip + fh_other]\n"
        "lea ecx, [rax + rax*2]\n"
        "1:\n"
        "mov rax, qword ptr [rip + fh_pointer]\n"
        "call rax\n"
        "add rsp, 0x28\n"
        "ret\n");
}

/* `fh_helper(0); b->slot18();` for an object in the second parameter:
 * RCX is that object, the call's `this`. */
NAKED int64_t fh_this(int64_t a, void *b) {
    ASM("push rbx\n"
        "sub rsp, 0x20\n"
        "mov rbx, rdx\n"
        "xor ecx, ecx\n"
        "call fh_helper\n"
        "mov rax, qword ptr [rbx]\n"
        "mov rcx, rbx\n"
        "call qword ptr [rax + 0x90]\n"
        "add rsp, 0x20\n"
        "pop rbx\n"
        "ret\n");
}

int entry(void) { return 0; }
