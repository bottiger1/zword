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

int entry(void) { return 0; }
